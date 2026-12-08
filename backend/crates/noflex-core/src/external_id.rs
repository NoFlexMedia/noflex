// SPDX-License-Identifier: AGPL-3.0-only
//
// Identifiers in open namespaces. Core knows only the true standards (ISBN,
// ASIN, IMDb) and normalizes those; every other namespace belongs to whichever
// plugins declare it, and is plain data to everything else. A namespace nobody
// describes any more is still kept and matched, just shown bare.

use std::{collections::BTreeMap, sync::Arc};

use async_graphql::{InputObject, SimpleObject};
use serde::{Deserialize, Serialize};

use crate::model::WorkKind;

/// ISBN-13 digits; an ISBN-10 is converted.
pub const ISBN: &str = "isbn";
/// Amazon's and Audible's product id, upper-case.
pub const ASIN: &str = "asin";
/// IMDb's `tt…` title and `nm…` name ids.
pub const IMDB: &str = "imdb";

/// Longest namespace accepted.
const MAX_NAMESPACE_BYTES: usize = 64;
/// Longest value accepted.
const MAX_VALUE_BYTES: usize = 512;

/// An identifier in a namespace: a provider's record of something, or a
/// standard identifier. Two ids name the same thing only when both parts are
/// equal, and an id is always read together with the kind of what it names,
/// as one provider's film and series ids may overlap.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, InputObject,
)]
#[graphql(name = "ExternalIdInput")]
pub struct ExternalId {
    /// Lowercase ASCII letters, digits and inner hyphens: `isbn`, `imdb`,
    /// or a plugin's (`tmdb`, `musicbrainz-release-group`).
    pub namespace: String,
    pub value: String,
}

impl ExternalId {
    pub fn new(namespace: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            value: value.into(),
        }
    }

    /// Whether this is in `namespace`.
    pub fn is(&self, namespace: &str) -> bool {
        self.namespace == namespace
    }

    /// This id as it's stored and compared: the namespace trimmed and
    /// lower-cased, the value trimmed, and a standard id in its canonical
    /// form. `None` for a namespace that isn't one, an empty or overlong
    /// value, or a standard id that doesn't parse.
    #[must_use]
    pub fn normalized(&self) -> Option<Self> {
        let namespace = self.namespace.trim().to_ascii_lowercase();
        if !is_namespace(&namespace) {
            return None;
        }
        let value = self.value.trim();
        if value.is_empty() || value.len() > MAX_VALUE_BYTES {
            return None;
        }
        let value = match namespace.as_str() {
            ISBN => crate::text::isbn13(value)?,
            ASIN => {
                let asin = value.to_ascii_uppercase();
                (asin.len() == 10 && asin.bytes().all(|b| b.is_ascii_alphanumeric()))
                    .then_some(asin)?
            }
            IMDB => {
                let imdb = value.to_ascii_lowercase();
                let digits = imdb
                    .strip_prefix("tt")
                    .or_else(|| imdb.strip_prefix("nm"))?;
                (digits.len() >= 5 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(imdb)?
            }
            _ => value.to_string(),
        };
        Some(Self { namespace, value })
    }

    /// `ids` normalized, with those that don't parse and repeats left out,
    /// in their first order.
    pub fn normalize_all(ids: impl IntoIterator<Item = Self>) -> Vec<Self> {
        let mut out: Vec<Self> = Vec::new();
        for id in ids {
            if let Some(id) = id.normalized()
                && !out.contains(&id)
            {
                out.push(id);
            }
        }
        out
    }
}

/// Whether `namespace` is one: 1–64 lowercase ASCII letters, digits and
/// inner hyphens.
pub fn is_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= MAX_NAMESPACE_BYTES
        && !namespace.starts_with('-')
        && !namespace.ends_with('-')
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// What an id identifies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdScope {
    /// The work itself, whatever edition or release: a film, a series, a
    /// book across its printings and recordings. Works sharing one are the
    /// same work.
    #[default]
    Work,
    /// Only one edition or release of it (a printing's ISBN, a product's
    /// ASIN): works sharing one may still be different formats of a book,
    /// and requests and the library aren't matched by it.
    Edition,
}

/// What an id names, which picks its link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdSubject {
    Work(WorkKind),
    Person,
    Collection,
}

impl IdSubject {
    /// The key a namespace's `links` table names this subject by:
    /// `movie`, `series`, `audio_book`, …, `person`, `collection`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Work(kind) => match kind {
                WorkKind::Movie => "movie",
                WorkKind::Series => "series",
                WorkKind::Season => "season",
                WorkKind::Episode => "episode",
                WorkKind::Album => "album",
                WorkKind::Track => "track",
                WorkKind::Artist => "artist",
                WorkKind::AudioBook => "audio_book",
                WorkKind::Photo => "photo",
                WorkKind::Book => "book",
            },
            Self::Person => "person",
            Self::Collection => "collection",
        }
    }
}

/// How a namespace is shown and what its ids identify, as a plugin's
/// manifest or core describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdNamespace {
    /// What it's called where an id shows ("TMDB", "ISBN").
    pub label: String,
    #[serde(default)]
    pub scope: IdScope,
    /// An `http(s)` URL template where `{value}` stands for the id's value,
    /// for any subject `links` doesn't name.
    #[serde(default)]
    pub link: Option<String>,
    /// Templates by [`IdSubject::key`], over `link`.
    #[serde(default)]
    pub links: BTreeMap<String, String>,
}

impl IdNamespace {
    /// Where `value` leads for `subject`, when the namespace says.
    pub fn url(&self, value: &str, subject: IdSubject) -> Option<String> {
        let template = self.links.get(subject.key()).or(self.link.as_ref())?;
        Some(template.replace("{value}", &escape_value(value)))
    }

    /// Whether `template` is one a namespace may link with: absolute `http`
    /// or `https`, naming `{value}` once.
    pub fn is_link_template(template: &str) -> bool {
        (template.starts_with("https://") || template.starts_with("http://"))
            && template.matches("{value}").count() == 1
    }
}

/// `value` as it may sit in a URL's path or query: everything but unreserved
/// characters and `/` percent-encoded, so a provider's path-shaped ids
/// (`movie/603`) read as written and nothing else can change the URL.
fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What core itself knows of a namespace: the standards it owns.
pub fn core_namespace(namespace: &str) -> Option<IdNamespace> {
    let (label, scope, link, links): (&str, IdScope, Option<&str>, &[(&str, &str)]) =
        match namespace {
            ISBN => ("ISBN", IdScope::Edition, None, &[]),
            ASIN => ("ASIN", IdScope::Edition, None, &[]),
            IMDB => (
                "IMDb",
                IdScope::Work,
                Some("https://www.imdb.com/title/{value}/"),
                &[("person", "https://www.imdb.com/name/{value}/")],
            ),
            _ => return None,
        };
    Some(IdNamespace {
        label: label.to_string(),
        scope,
        link: link.map(str::to_string),
        links: links
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    })
}

/// How a rating source is shown, as a ratings or metadata plugin's manifest
/// describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatingSourceInfo {
    /// What it's called where its rating shows ("IMDb").
    pub label: String,
    /// How its value reads.
    #[serde(default)]
    pub format: RatingFormat,
}

/// How a rating's value reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RatingFormat {
    /// A score out of its scale: "7.8/10".
    #[default]
    Score,
    /// A share out of 100, written with a percent sign: "87%".
    Percent,
}

/// What the loaded plugins say about the namespaces and rating sources they
/// name. Answers change as plugins come and go; nothing stored depends on
/// them.
pub trait Vocabulary: Send + Sync {
    /// How `namespace` is shown and what its ids identify, from the
    /// highest-priority plugin that describes it, else core.
    fn namespace(&self, namespace: &str) -> Option<IdNamespace>;

    /// How `source` is shown, from a plugin that reports it.
    fn rating_source(&self, source: &str) -> Option<RatingSourceInfo>;
}

/// What `namespace` identifies under `vocabulary`; a namespace nobody
/// describes is taken to identify works.
pub fn scope_of(vocabulary: Option<&dyn Vocabulary>, namespace: &str) -> IdScope {
    vocabulary
        .and_then(|v| v.namespace(namespace))
        .or_else(|| core_namespace(namespace))
        .map(|n| n.scope)
        .unwrap_or_default()
}

/// The ids among `ids` that identify the work itself, which requests,
/// watchlists and the library match on.
pub fn work_scoped<'a>(
    vocabulary: Option<&'a dyn Vocabulary>,
    ids: &'a [ExternalId],
) -> impl Iterator<Item = &'a ExternalId> + 'a {
    ids.iter()
        .filter(move |id| scope_of(vocabulary, &id.namespace) == IdScope::Work)
}

/// An id as clients show it: opaque, with its label and link worked out by
/// the server.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
#[graphql(name = "ExternalId")]
pub struct ExternalIdView {
    pub namespace: String,
    pub value: String,
    /// What to call it ("TMDB"); the namespace itself when nothing loaded
    /// describes it.
    pub label: String,
    /// Where it leads, when its namespace says.
    pub url: Option<String>,
}

impl ExternalIdView {
    pub fn new(id: &ExternalId, subject: IdSubject, vocabulary: Option<&dyn Vocabulary>) -> Self {
        let described = vocabulary
            .and_then(|v| v.namespace(&id.namespace))
            .or_else(|| core_namespace(&id.namespace));
        Self {
            namespace: id.namespace.clone(),
            value: id.value.clone(),
            label: described
                .as_ref()
                .map_or_else(|| id.namespace.clone(), |n| n.label.clone()),
            url: described.and_then(|n| n.url(&id.value, subject)),
        }
    }

    /// `id` for a GraphQL answer, described by the context's [`Vocabulary`]
    /// when it has one.
    pub fn of(ctx: &async_graphql::Context<'_>, id: &ExternalId, subject: IdSubject) -> Self {
        Self::new(id, subject, vocabulary(ctx))
    }

    /// [`Self::of`] for each of `ids`.
    pub fn list(
        ctx: &async_graphql::Context<'_>,
        ids: &[ExternalId],
        subject: IdSubject,
    ) -> Vec<Self> {
        let vocabulary = vocabulary(ctx);
        ids.iter()
            .map(|id| Self::new(id, subject, vocabulary))
            .collect()
    }
}

/// The [`Vocabulary`] a GraphQL schema was given, if any.
pub fn vocabulary<'a>(ctx: &'a async_graphql::Context<'_>) -> Option<&'a dyn Vocabulary> {
    ctx.data_opt::<Arc<dyn Vocabulary>>().map(Arc::as_ref)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standards_are_normalized_and_others_kept_as_written() {
        let norm = |ns: &str, v: &str| ExternalId::new(ns, v).normalized();
        assert_eq!(
            norm(" ISBN ", "0-7653-1688-9"),
            Some(ExternalId::new(ISBN, "9780765316882"))
        );
        assert_eq!(norm(ISBN, "0-7653-1688-8"), None, "check digit");
        assert_eq!(
            norm(ASIN, "b002uzmlxm"),
            Some(ExternalId::new(ASIN, "B002UZMLXM"))
        );
        assert_eq!(
            norm(IMDB, "TT0133093"),
            Some(ExternalId::new(IMDB, "tt0133093"))
        );
        assert_eq!(norm(IMDB, "0133093"), None);
        assert_eq!(
            norm("ExampleCat", " Shelf/42 "),
            Some(ExternalId::new("examplecat", "Shelf/42"))
        );
        for bad in ["", "-x", "x-", "a b", "a/b", "ü"] {
            assert_eq!(norm(bad, "1"), None, "{bad:?}");
        }
        assert_eq!(norm("tmdb", "  "), None);
    }

    #[test]
    fn links_fill_the_value_in_by_subject() {
        let ns = IdNamespace {
            label: "Example".into(),
            scope: IdScope::Work,
            link: Some("https://example.org/{value}".into()),
            links: BTreeMap::from([("series".into(), "https://example.org/tv/{value}".into())]),
        };
        assert_eq!(
            ns.url("movie/603", IdSubject::Work(WorkKind::Movie))
                .as_deref(),
            Some("https://example.org/movie/603")
        );
        assert_eq!(
            ns.url("1 2?x", IdSubject::Work(WorkKind::Series))
                .as_deref(),
            Some("https://example.org/tv/1%202%3Fx")
        );
        assert!(IdNamespace::is_link_template("https://a.b/{value}"));
        assert!(!IdNamespace::is_link_template("javascript:{value}"));
        assert!(!IdNamespace::is_link_template("https://a.b/"));
    }

    #[test]
    fn an_undescribed_namespace_is_shown_bare_and_counts_as_a_work() {
        let id = ExternalId::new("examplecat", "42");
        let view = ExternalIdView::new(&id, IdSubject::Work(WorkKind::Movie), None);
        assert_eq!(view.label, "examplecat");
        assert_eq!(view.url, None);
        assert_eq!(scope_of(None, "examplecat"), IdScope::Work);
        assert_eq!(scope_of(None, ISBN), IdScope::Edition);
        let imdb =
            ExternalIdView::new(&ExternalId::new(IMDB, "nm0000206"), IdSubject::Person, None);
        assert_eq!(
            imdb.url.as_deref(),
            Some("https://www.imdb.com/name/nm0000206/")
        );
    }
}
