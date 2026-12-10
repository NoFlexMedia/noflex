// SPDX-License-Identifier: AGPL-3.0-only
//
// Filling in what a work's match left empty. The provider that matched a
// work keeps its answer whole; afterwards every other provider whose
// manifest says `enrich` is asked, by the ids the work carries, and may write
// only what's empty (`noflex_metadata::fill`). Each answer's ids go to the
// next, so a provider that resolves one id to many (Wikidata) opens the work
// to those who know only theirs. Works wait in the store's fill queue, so a
// first scan's thousands of matches are filled in at the worker's pace and a
// restart loses none of them.

use noflex_core::{
    EditionId, ExternalId, TagTarget, WorkField, WorkId, WorkKind, providers::MetadataPayload,
};
use noflex_metadata::{edition_book, fill, matched_edition, merge_external_id, provider_chapters};
use noflex_storage::domain::{ChaptersSource, EditionBook, Work, WorkFill};
use time::OffsetDateTime;

use super::{MetadataError, MetadataService, persist_tags, usable_ratings};
use crate::{HookKind, HostError, LoadedPlugin, PluginId, plugin_types, registry::to_wit_id};

/// Times a provider that's busy is asked again before the work waits.
const OVERLOADED_RETRIES: u32 = 3;
const OVERLOADED_BACKOFF: std::time::Duration = std::time::Duration::from_millis(200);

/// What [`MetadataService::fill_in`] did with one work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillIn {
    /// Every provider that fills in was asked; this many added something.
    Filled(u32),
    /// Not matched, or matched again meanwhile (which queues it again).
    Skipped,
    /// `provider` can't answer for now; the work stays queued.
    Deferred {
        provider: PluginId,
        retry_after_secs: u32,
    },
}

/// One provider's answer for a work.
enum Answer {
    Payload(Box<MetadataPayload>),
    /// It knows none of the work's ids.
    Unknown,
    /// It failed: what it filled before stays.
    Failed,
    Deferred(u32),
}

impl MetadataService {
    /// Whether any loaded plugin fills in what matches leave empty.
    pub fn has_fillers(&self) -> bool {
        self.registry
            .exporters_of(HookKind::Metadata)
            .iter()
            .filter_map(|id| self.registry.get_plugin(id))
            .any(|plugin| plugin.manifest.enrich)
    }

    /// What the worker waits on for queued works to fill in.
    pub fn fill_wake(&self) -> std::sync::Arc<tokio::sync::Notify> {
        std::sync::Arc::clone(&self.fill_wake)
    }

    /// After `payload` from the matching provider was applied to `work`:
    /// hand it back what it now holds of what others filled ([`fill::fills_kept`])
    /// and queue the work for the others to fill in again. Failures are
    /// logged; the match is already stored.
    pub(super) async fn matched(
        &self,
        work: &Work,
        payload: &MetadataPayload,
        changed: &[WorkField],
        edition: Option<(EditionId, bool)>,
    ) {
        match self.storage.work_fills(work.id).await {
            Ok(fills) if !fills.is_empty() => {
                let details = edition_book(payload);
                let edition_details = edition.zip(details.as_ref()).map(|((id, _), d)| (id, d));
                let chapters = edition.is_some_and(|(_, written)| written);
                let positions = match self
                    .storage
                    .tag_assignments_for_target(TagTarget::Work(work.id))
                    .await
                {
                    Ok(assignments) => fill::positions_held(&assignments, payload),
                    Err(error) => {
                        tracing::warn!(work = %work.id, %error, "metadata: series not read");
                        Vec::new()
                    }
                };
                let kept = fill::fills_kept(
                    fills.clone(),
                    changed,
                    edition_details,
                    chapters,
                    &positions,
                );
                if kept != fills
                    && let Err(error) = self.storage.replace_work_fills(work.id, &kept).await
                {
                    tracing::warn!(work = %work.id, %error, "metadata: fills not handed back");
                }
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(work = %work.id, %error, "metadata: fills not read"),
        }
        if !self.has_fillers() {
            return;
        }
        match self.storage.queue_work_fill(work.id).await {
            Ok(()) => self.fill_wake.notify_one(),
            Err(error) => {
                tracing::warn!(work = %work.id, %error, "metadata: work not queued to fill in")
            }
        }
    }

    /// Ask each provider that fills in (manifest `enrich`), in the work's
    /// candidate order and passing over the one that matched it, for what
    /// it knows of the work by its ids, and write what it may
    /// ([`noflex_metadata::fill`]). A provider that knows none of the ids
    /// has what it filled before taken back; one that fails keeps it.
    ///
    /// # Errors
    /// [`MetadataError::WorkNotFound`] for a work that's gone, and storage
    /// failures.
    pub async fn fill_in(&self, id: WorkId) -> Result<FillIn, MetadataError> {
        let (work, library) = self.load(id).await?;
        let Some(matched_by) = work.metadata_provider.clone() else {
            return Ok(FillIn::Skipped);
        };
        let mut fillers = Vec::new();
        for candidate in self
            .candidates(HookKind::Metadata, work.kind, library.as_ref())
            .await
        {
            if candidate.0 == matched_by {
                continue;
            }
            if let Some(plugin) = self.registry.get_plugin(&candidate)
                && plugin.manifest.enrich
            {
                fillers.push(plugin);
            }
        }
        let mut ids = self.known_ids(&work).await?;
        let mut filled = 0;
        for plugin in fillers {
            let answer = match ask(&plugin, &ids).await {
                Answer::Payload(payload) => Some(payload),
                Answer::Unknown => None,
                Answer::Failed => continue,
                Answer::Deferred(retry_after_secs) => {
                    return Ok(FillIn::Deferred {
                        provider: plugin.id.clone(),
                        retry_after_secs,
                    });
                }
            };
            for found in answer.iter().flat_map(|p| &p.external_ids) {
                if let Some(found) = found.normalized()
                    && !ids.contains(&found)
                {
                    ids.push(found);
                }
            }
            match self
                .write_fill(id, &matched_by, &plugin.id, answer.as_deref())
                .await?
            {
                Some(true) => filled += 1,
                Some(false) => {}
                None => return Ok(FillIn::Skipped),
            }
        }
        Ok(FillIn::Filled(filled))
    }

    /// Every id `work` and its editions carry, normalized, each once.
    async fn known_ids(&self, work: &Work) -> Result<Vec<ExternalId>, MetadataError> {
        let mut ids: Vec<ExternalId> = Vec::new();
        let mut push = |id: ExternalId| {
            if let Some(id) = id.normalized()
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        };
        for id in &work.external_ids {
            push(id.clone());
        }
        for edition in self.storage.editions_for_work(work.id).await? {
            if let Some(book) = self.storage.edition_book(edition.id).await? {
                for (namespace, value) in [
                    (noflex_core::external_id::ISBN, book.isbn),
                    (noflex_core::external_id::ASIN, book.asin),
                ] {
                    if let Some(value) = value {
                        push(ExternalId::new(namespace, value));
                    }
                }
            }
        }
        Ok(ids)
    }

    /// Write what `provider`'s `payload` may fill on work `id` (`None`: it
    /// knows the work no more), under the work's lock. `None` when the work
    /// was matched by another provider than `matched_by` meanwhile; otherwise
    /// whether `provider` now contributes anything.
    async fn write_fill(
        &self,
        id: WorkId,
        matched_by: &str,
        provider: &PluginId,
        payload: Option<&MetadataPayload>,
    ) -> Result<Option<bool>, MetadataError> {
        let _writing = self.writing.lock(id).await;
        let (mut work, _) = self.load(id).await?;
        if work.metadata_provider.as_deref() != Some(matched_by) {
            return Ok(None);
        }
        let name = provider.0.as_str();
        let fills = self.storage.work_fills(id).await?;
        let mut kept: Vec<WorkFill> = fills
            .iter()
            .filter(|f| f.provider != name || f.field.starts_with("edition/"))
            .cloned()
            .collect();

        let (filled, mut changed) = fill::fill_work(&mut work, payload, name, &fills);
        let overview_was_ours = fills
            .iter()
            .any(|f| f.field == "overview" && f.provider == name);
        let overview_is_ours = filled.iter().any(|field| field == "overview");
        let mut contributed = !filled.is_empty();
        kept.extend(filled.into_iter().map(|field| WorkFill {
            field,
            provider: name.to_string(),
        }));
        let mut ids_changed = false;
        for found in payload.iter().flat_map(|p| &p.external_ids) {
            ids_changed |= merge_external_id(&mut work, found.clone());
        }
        if changed || ids_changed {
            work.updated_at = OffsetDateTime::now_utc();
            self.storage.upsert_work(&work).await?;
        }
        // The overview's credit goes and comes with it.
        if overview_is_ours || overview_was_ours {
            let source = payload
                .filter(|_| overview_is_ours)
                .and_then(|p| p.overview_source.as_ref());
            self.storage.set_work_overview_source(id, source).await?;
        }

        let assignments = self
            .storage
            .tag_assignments_for_target(TagTarget::Work(id))
            .await?;
        let tags = fill::fill_tags(&work, payload, name, &assignments);
        contributed |= !tags.drafts.is_empty();
        changed |= !tags.drafts.is_empty() || !tags.stale.is_empty();
        let people = persist_tags(self.storage.as_ref(), id, name, &tags.drafts).await?;
        for tag in tags.stale {
            self.storage.unassign_tag(tag, TagTarget::Work(id)).await?;
        }
        self.fetch_photos_later(provider, people);
        // A series the match names without a position gets this answer's,
        // the assignment staying the match's.
        for place in fill::fill_positions(&work, payload, name, &assignments, &fills) {
            if let Some(metadata) = &place.metadata {
                self.storage
                    .assign_tag_with_metadata(
                        place.tag,
                        TagTarget::Work(id),
                        place.weight,
                        &place.source,
                        metadata,
                    )
                    .await?;
                changed = true;
            }
            if place.filled {
                contributed = true;
                kept.push(WorkFill {
                    field: fill::series_position_field(place.tag),
                    provider: name.to_string(),
                });
            }
        }

        let ratings = payload
            .map(|p| usable_ratings(name, &p.ratings))
            .unwrap_or_default();
        if let Err(error) = self.storage.replace_work_ratings(id, name, &ratings).await {
            tracing::warn!(work = %id, plugin = %name, %error, "metadata: filled-in ratings not stored");
        }

        if matches!(work.kind, WorkKind::Book | WorkKind::AudioBook) {
            contributed |= self
                .fill_editions(&work, provider, payload, &fills, &mut kept)
                .await?;
        }
        if kept != fills {
            self.storage.replace_work_fills(id, &kept).await?;
        }
        if changed {
            // As for a match: vectors are computed from what's written here.
            if let Err(error) = self.storage.delete_work_embeddings(id).await {
                tracing::warn!(work = %id, %error, "metadata: stale embedding not cleared");
            }
        }
        tracing::debug!(work = %id, plugin = %name, contributed, "metadata: filled in");
        Ok(Some(contributed))
    }

    /// The edition half of [`Self::write_fill`]: the edition `payload`
    /// describes has its empty details filled and, for a recording whose
    /// chapters are its files' own generic ones (or `provider`'s), its
    /// chapters; with no `payload`, every edition has `provider`'s details
    /// taken back. Records what's `provider`'s in `kept`; returns whether it
    /// contributes anything.
    async fn fill_editions(
        &self,
        work: &Work,
        provider: &PluginId,
        payload: Option<&MetadataPayload>,
        fills: &[WorkFill],
        kept: &mut Vec<WorkFill>,
    ) -> Result<bool, MetadataError> {
        let name = provider.0.as_str();
        let mut editions = Vec::new();
        for edition in self.storage.editions_for_work(work.id).await? {
            let stored = self.storage.edition_book(edition.id).await?;
            editions.push((edition, stored));
        }
        let target = payload
            .and_then(|p| matched_edition(&editions, p))
            .map(|e| e.id);
        let mut contributed = false;
        for (edition, stored) in &editions {
            let details: Option<EditionBook> = match (payload, target) {
                (None, _) => None,
                (Some(p), Some(t)) if t == edition.id => match edition_book(p) {
                    Some(details) => Some(details),
                    None => continue,
                },
                _ => continue,
            };
            let prefix = fill::edition_field(edition.id, "");
            let chapters_key = fill::chapters_field(edition.id);
            kept.retain(|f| {
                f.provider != name || !f.field.starts_with(&prefix) || f.field == chapters_key
            });
            let before = stored.clone().unwrap_or_default();
            let (after, filled) =
                fill::fill_edition(edition.id, &before, details.as_ref(), name, fills);
            if after != before {
                self.storage.set_edition_book(edition.id, &after).await?;
            }
            contributed |= !filled.is_empty();
            kept.extend(filled.into_iter().map(|field| WorkFill {
                field,
                provider: name.to_string(),
            }));

            let ours = fills
                .iter()
                .any(|f| f.field == chapters_key && f.provider == name);
            let book = payload.and_then(|p| p.book.as_ref());
            let Some(book) = book.filter(|_| work.kind == WorkKind::AudioBook) else {
                contributed |= ours;
                continue;
            };
            // Another provider's chapters, the matching one's above all, are
            // never replaced by a fill.
            if edition.chapters_source == ChaptersSource::Provider && !ours {
                continue;
            }
            let part_starts = self.part_starts(edition.id).await?;
            let replacing: &[ChaptersSource] = if ours {
                &[ChaptersSource::File, ChaptersSource::Provider]
            } else {
                &[ChaptersSource::File]
            };
            let written = match provider_chapters(book, edition, &part_starts) {
                Some(chapters) => {
                    self.storage
                        .set_edition_chapters(
                            edition.id,
                            &chapters,
                            ChaptersSource::Provider,
                            replacing,
                        )
                        .await?
                }
                None => false,
            };
            if written && !ours {
                kept.push(WorkFill {
                    field: chapters_key,
                    provider: name.to_string(),
                });
            }
            contributed |= written || ours;
        }
        Ok(contributed)
    }
}

/// `plugin`'s answer for a work carrying `ids`: the first id it knows. A
/// provider that's busy is asked again briefly.
async fn ask(plugin: &LoadedPlugin, ids: &[ExternalId]) -> Answer {
    for id in ids {
        let wit = to_wit_id(id);
        let mut backoff = OVERLOADED_BACKOFF;
        let mut attempt = 0;
        let outcome = loop {
            match plugin.call_fetch(wit.clone()).await {
                Err(HostError::Overloaded { .. }) if attempt < OVERLOADED_RETRIES => {
                    attempt += 1;
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
                outcome => break outcome,
            }
        };
        match outcome {
            Ok(Ok(payload)) => {
                return Answer::Payload(Box::new(crate::metadata_payload_from_wit(payload)));
            }
            Ok(Err(
                plugin_types::PluginError::NotFound | plugin_types::PluginError::BadInput(_),
            )) => {}
            Ok(Err(plugin_types::PluginError::RateLimited(secs))) => return Answer::Deferred(secs),
            Err(HostError::Overloaded { .. }) => return Answer::Deferred(1),
            Ok(Err(error)) => {
                tracing::debug!(plugin = %plugin.id.0, ?error, "fill in: provider failed");
                return Answer::Failed;
            }
            Err(error) => {
                tracing::debug!(plugin = %plugin.id.0, %error, "fill in: dispatch failed");
                return Answer::Failed;
            }
        }
    }
    Answer::Unknown
}
