// SPDX-License-Identifier: AGPL-3.0-only
//
// The `segments`, `lyrics`, `discovery` and `acquisition` exports: their bindings, the
// calls the instance task runs for them, and the answers it sends back. Each
// interface is one `HookCall` carrying an operation, so a new operation is a
// variant here rather than a new arm through the instance task.

use wasmtime::component::Accessor;

use crate::{HostError, PluginCtx, dispatch::CallTable, plugin::invoke};

/// Bindings for the four interfaces. Each world also exports `background`,
/// so a plugin exporting only one of them still runs its tasks.
pub(crate) mod bindings {
    pub mod segments {
        wasmtime::component::bindgen!({
            inline: "
                package noflex:segments-host;
                world segments {
                    export noflex:plugin/segments@0.1.0;
                    export noflex:plugin/background@0.1.0;
                }
            ",
            path: "../noflex-plugin-wit/wit",
            world: "noflex:segments-host/segments",
            with: {
                "noflex:plugin/types": crate::bindings::metadata_only::noflex::plugin::types,
            },
        });
    }

    pub mod lyrics {
        wasmtime::component::bindgen!({
            inline: "
                package noflex:lyrics-host;
                world lyrics {
                    export noflex:plugin/lyrics@0.1.0;
                    export noflex:plugin/background@0.1.0;
                }
            ",
            path: "../noflex-plugin-wit/wit",
            world: "noflex:lyrics-host/lyrics",
            with: {
                "noflex:plugin/types": crate::bindings::metadata_only::noflex::plugin::types,
            },
        });
    }

    pub mod discovery {
        wasmtime::component::bindgen!({
            inline: "
                package noflex:discovery-host;
                world discovery {
                    export noflex:plugin/discovery@0.1.0;
                    export noflex:plugin/background@0.1.0;
                }
            ",
            path: "../noflex-plugin-wit/wit",
            world: "noflex:discovery-host/discovery",
            with: {
                "noflex:plugin/types": crate::bindings::metadata_only::noflex::plugin::types,
            },
        });
    }

    pub mod acquisition {
        wasmtime::component::bindgen!({
            inline: "
                package noflex:acquisition-host;
                world acquisition {
                    export noflex:plugin/acquisition@0.1.0;
                    export noflex:plugin/background@0.1.0;
                }
            ",
            path: "../noflex-plugin-wit/wit",
            world: "noflex:acquisition-host/acquisition",
            with: {
                "noflex:plugin/types": crate::bindings::metadata_only::noflex::plugin::types,
            },
        });
    }
}

pub(crate) use bindings::{
    acquisition::Acquisition as AcquisitionPlugin, discovery::Discovery as DiscoveryPlugin,
    lyrics::Lyrics as LyricsPlugin, segments::Segments as SegmentsPlugin,
};
pub use bindings::{
    acquisition::exports::noflex::plugin::acquisition as acq,
    discovery::exports::noflex::plugin::discovery as disc,
    lyrics::exports::noflex::plugin::lyrics as lyr,
    segments::exports::noflex::plugin::segments as seg,
};

use crate::plugin_types::{ExternalId, PluginError, WorkKind};

/// A plugin's answer, or why it gave none: the outer error is the host's
/// (dispatch, trap, deadline), the inner the plugin's.
pub type HookOutcome<T> = Result<Result<T, PluginError>, HostError>;

/// One `discovery` operation.
#[derive(Debug)]
pub enum DiscoveryOp {
    Browse {
        kind: WorkKind,
        /// Boxed: a filter is far larger than any other operation.
        request: Box<disc::BrowseRequest>,
        page: u32,
        language: Option<String>,
        region: Option<String>,
    },
    Choices {
        kind: WorkKind,
        facet: disc::Facet,
        query: disc::ChoiceQuery,
        language: Option<String>,
        region: Option<String>,
    },
    Details {
        kind: WorkKind,
        id: ExternalId,
        language: Option<String>,
    },
    Season {
        series: ExternalId,
        number: u32,
        language: Option<String>,
    },
    Person {
        id: ExternalId,
        language: Option<String>,
    },
}

/// What a [`DiscoveryOp`] answers, variant for variant.
#[derive(Debug)]
pub enum DiscoveryAnswer {
    Page(disc::DiscoverPage),
    Choices(Vec<disc::Choice>),
    Details(Box<disc::DiscoverDetails>),
    Season(disc::DiscoverSeason),
    Person(disc::DiscoverPersonDetails),
}

/// One `acquisition` operation on one of the plugin's connections.
#[derive(Debug)]
pub enum AcquisitionOp {
    Describe,
    Inspect {
        target: acq::AcquisitionTarget,
        quality_4k: bool,
    },
    Submit(Box<acq::AcquisitionSubmission>),
    Update(Box<acq::AcquisitionChange>),
    Status(Vec<acq::StatusQuery>),
    Cancel(acq::StatusQuery),
    Retry(acq::StatusQuery),
    ListRequests {
        since: Option<String>,
    },
    Decide {
        upstream_ref: String,
        approve: bool,
    },
}

/// What an [`AcquisitionOp`] answers, variant for variant.
#[derive(Debug)]
pub enum AcquisitionAnswer {
    Info(acq::ConnectionInfo),
    Lookup(acq::LookupResult),
    Status(acq::AcquisitionStatus),
    Statuses(Vec<acq::AcquisitionStatus>),
    Requests(Vec<acq::ExternalRequest>),
    Done,
}

/// Run `segments.fetch`.
pub(crate) async fn segments(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: std::time::Instant,
    plugin: &SegmentsPlugin,
    query: seg::SegmentQuery,
) -> HookOutcome<seg::SegmentsAnswer> {
    let func = plugin.noflex_plugin_segments().func_fetch();
    invoke(
        accessor,
        calls,
        deadline,
        func,
        (query,),
        None,
        "segments.fetch",
    )
    .await
    .map(|(r,)| r)
}

/// Run `lyrics.fetch`.
pub(crate) async fn lyrics(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: std::time::Instant,
    plugin: &LyricsPlugin,
    query: lyr::LyricsQuery,
) -> HookOutcome<lyr::LyricsAnswer> {
    let func = plugin.noflex_plugin_lyrics().func_fetch();
    invoke(
        accessor,
        calls,
        deadline,
        func,
        (query,),
        None,
        "lyrics.fetch",
    )
    .await
    .map(|(r,)| r)
}

/// Run one discovery operation.
pub(crate) async fn discovery(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: std::time::Instant,
    plugin: &DiscoveryPlugin,
    op: DiscoveryOp,
) -> HookOutcome<DiscoveryAnswer> {
    let hook = plugin.noflex_plugin_discovery();
    Ok(match op {
        DiscoveryOp::Browse {
            kind,
            request,
            page,
            language,
            region,
        } => invoke(
            accessor,
            calls,
            deadline,
            hook.func_browse(),
            (kind, *request, page, language, region),
            None,
            "discovery.browse",
        )
        .await?
        .0
        .map(DiscoveryAnswer::Page),
        DiscoveryOp::Choices {
            kind,
            facet,
            query,
            language,
            region,
        } => invoke(
            accessor,
            calls,
            deadline,
            hook.func_choices(),
            (kind, facet, query, language, region),
            None,
            "discovery.choices",
        )
        .await?
        .0
        .map(DiscoveryAnswer::Choices),
        DiscoveryOp::Details { kind, id, language } => invoke(
            accessor,
            calls,
            deadline,
            hook.func_details(),
            (kind, id, language),
            None,
            "discovery.details",
        )
        .await?
        .0
        .map(|d| DiscoveryAnswer::Details(Box::new(d))),
        DiscoveryOp::Season {
            series,
            number,
            language,
        } => invoke(
            accessor,
            calls,
            deadline,
            hook.func_season(),
            (series, number, language),
            None,
            "discovery.season",
        )
        .await?
        .0
        .map(DiscoveryAnswer::Season),
        DiscoveryOp::Person { id, language } => invoke(
            accessor,
            calls,
            deadline,
            hook.func_person(),
            (id, language),
            None,
            "discovery.person",
        )
        .await?
        .0
        .map(DiscoveryAnswer::Person),
    })
}

/// Run one acquisition operation on `connection`.
pub(crate) async fn acquisition(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: std::time::Instant,
    plugin: &AcquisitionPlugin,
    connection: String,
    op: AcquisitionOp,
) -> HookOutcome<AcquisitionAnswer> {
    let hook = plugin.noflex_plugin_acquisition();
    macro_rules! call {
        ($func:ident, $name:literal, $args:expr) => {
            invoke(accessor, calls, deadline, hook.$func(), $args, None, $name)
                .await?
                .0
        };
    }
    Ok(match op {
        AcquisitionOp::Describe => {
            call!(func_describe, "acquisition.describe", (connection,)).map(AcquisitionAnswer::Info)
        }
        AcquisitionOp::Inspect { target, quality_4k } => call!(
            func_inspect,
            "acquisition.inspect",
            (connection, target, quality_4k)
        )
        .map(AcquisitionAnswer::Lookup),
        AcquisitionOp::Submit(submission) => {
            call!(func_submit, "acquisition.submit", (connection, *submission))
                .map(AcquisitionAnswer::Status)
        }
        AcquisitionOp::Update(change) => {
            call!(func_update, "acquisition.update", (connection, *change))
                .map(AcquisitionAnswer::Status)
        }
        AcquisitionOp::Status(queries) => {
            call!(func_status, "acquisition.status", (connection, queries))
                .map(AcquisitionAnswer::Statuses)
        }
        AcquisitionOp::Cancel(query) => {
            call!(func_cancel, "acquisition.cancel", (connection, query))
                .map(|()| AcquisitionAnswer::Done)
        }
        AcquisitionOp::Retry(query) => call!(func_retry, "acquisition.retry", (connection, query))
            .map(AcquisitionAnswer::Status),
        AcquisitionOp::ListRequests { since } => call!(
            func_list_requests,
            "acquisition.list-requests",
            (connection, since)
        )
        .map(AcquisitionAnswer::Requests),
        AcquisitionOp::Decide {
            upstream_ref,
            approve,
        } => call!(
            func_decide,
            "acquisition.decide",
            (connection, upstream_ref, approve)
        )
        .map(|()| AcquisitionAnswer::Done),
    })
}
