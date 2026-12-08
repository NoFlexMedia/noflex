// SPDX-License-Identifier: AGPL-3.0-only
//
// What viewers may discover and request, and where approved requests go.
// Everything here is pure: the service loads the documents and applies them.

use async_graphql::{InputObject, SimpleObject};
use noflex_core::{LibraryId, UserId, WorkKind};
use noflex_storage::requests::{
    OptionValue, RequestOptions, RequestPolicyOverride, RequestQuality,
};
use serde::{Deserialize, Serialize};

/// The integration setting key [`RequestSettings`] are saved under.
pub const SETTINGS_KEY: &str = "requests";
/// The integration setting key the routes are saved under.
pub const ROUTES_KEY: &str = "acquisition_routes";

/// What a user may do, once defaults and their override are combined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject, InputObject)]
#[serde(default, rename_all = "camelCase")]
#[graphql(name = "RequestPolicy", input_name = "RequestPolicyInput")]
pub struct RequestPolicy {
    /// See titles outside the library.
    pub discover: bool,
    pub request_movies: bool,
    pub request_series: bool,
    /// Ask for 4K configurations.
    pub request_uhd: bool,
    pub auto_approve_movies: bool,
    pub auto_approve_series: bool,
    pub auto_approve_uhd: bool,
    /// Choose how a service fetches what they request (its profiles,
    /// folders, servers, as each service describes its options).
    pub advanced: bool,
    /// Requests allowed per period; null for no limit.
    pub movie_quota: Option<u32>,
    pub series_quota: Option<u32>,
    /// The period quotas count over, in days.
    pub quota_days: u32,
    /// No quota at all, whatever the numbers say.
    pub unlimited: bool,
    /// May have what they add to their watchlist requested for them, once
    /// they opt in themselves.
    pub auto_request_watchlist: bool,
    /// May report problems with what's in the library. Guests never may.
    pub report_problems: bool,
}

impl Default for RequestPolicy {
    fn default() -> Self {
        Self {
            discover: true,
            request_movies: true,
            request_series: true,
            request_uhd: false,
            auto_approve_movies: false,
            auto_approve_series: false,
            auto_approve_uhd: false,
            advanced: false,
            movie_quota: None,
            series_quota: None,
            quota_days: 7,
            unlimited: false,
            auto_request_watchlist: false,
            report_problems: true,
        }
    }
}

impl RequestPolicy {
    /// Everything allowed and approved, for administrators.
    pub fn privileged() -> Self {
        Self {
            discover: true,
            request_movies: true,
            request_series: true,
            request_uhd: true,
            auto_approve_movies: true,
            auto_approve_series: true,
            auto_approve_uhd: true,
            advanced: true,
            movie_quota: None,
            series_quota: None,
            quota_days: 7,
            unlimited: true,
            auto_request_watchlist: true,
            report_problems: true,
        }
    }

    /// These defaults with `user`'s override over them.
    pub fn with(&self, user: &RequestPolicyOverride) -> Self {
        Self {
            discover: user.discover.unwrap_or(self.discover),
            request_movies: user.request_movies.unwrap_or(self.request_movies),
            request_series: user.request_series.unwrap_or(self.request_series),
            request_uhd: user.request_uhd.unwrap_or(self.request_uhd),
            auto_approve_movies: user.auto_approve_movies.unwrap_or(self.auto_approve_movies),
            auto_approve_series: user.auto_approve_series.unwrap_or(self.auto_approve_series),
            auto_approve_uhd: user.auto_approve_uhd.unwrap_or(self.auto_approve_uhd),
            advanced: user.advanced.unwrap_or(self.advanced),
            movie_quota: user.movie_quota.or(self.movie_quota),
            series_quota: user.series_quota.or(self.series_quota),
            quota_days: user.quota_days.unwrap_or(self.quota_days).max(1),
            unlimited: user.unlimited.unwrap_or(self.unlimited),
            auto_request_watchlist: user
                .auto_request_watchlist
                .unwrap_or(self.auto_request_watchlist),
            report_problems: user.report_problems.unwrap_or(self.report_problems),
        }
    }

    pub fn may_request(&self, kind: WorkKind, quality: RequestQuality) -> bool {
        let kind_ok = match kind {
            WorkKind::Movie => self.request_movies,
            WorkKind::Series => self.request_series,
            _ => false,
        };
        kind_ok && (quality == RequestQuality::Standard || self.request_uhd)
    }

    pub fn auto_approves(&self, kind: WorkKind, quality: RequestQuality) -> bool {
        let kind_ok = match kind {
            WorkKind::Movie => self.auto_approve_movies,
            WorkKind::Series => self.auto_approve_series,
            _ => false,
        };
        kind_ok && (quality == RequestQuality::Standard || self.auto_approve_uhd)
    }

    /// The quota for `kind`, unless unlimited.
    pub fn quota(&self, kind: WorkKind) -> Option<u32> {
        if self.unlimited {
            return None;
        }
        match kind {
            WorkKind::Movie => self.movie_quota,
            WorkKind::Series => self.series_quota,
            _ => None,
        }
    }
}

/// Discovery's region until an administrator picks one: TMDb, the first
/// provider, knows the most streaming services and release dates there.
pub const DEFAULT_REGION: &str = "US";

/// `region` as discovery takes it: two ASCII letters, upper-cased.
pub fn region_code(region: &str) -> Option<String> {
    let region = region.trim();
    (region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| region.to_ascii_uppercase())
}

/// How the server's discovery and requests are set up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[serde(default, rename_all = "camelCase")]
pub struct RequestSettings {
    /// Let viewers browse titles outside the library. Off until an
    /// administrator turns it on: browsing sends what viewers look at to
    /// the discovery providers.
    pub discovery_enabled: bool,
    /// Where discovery counts upcoming and in-cinema films and streaming
    /// services: an ISO 3166-1 alpha-2 code.
    pub discovery_region: String,
    /// Let viewers request titles.
    pub requests_enabled: bool,
    /// What a user may do unless an administrator says otherwise for them.
    pub defaults: RequestPolicy,
    /// Mirror requests made in services with requests of their own (Seerr)
    /// into the approval queue.
    pub mirror_upstream: bool,
}

impl Default for RequestSettings {
    fn default() -> Self {
        Self {
            discovery_enabled: false,
            discovery_region: DEFAULT_REGION.to_string(),
            requests_enabled: true,
            defaults: RequestPolicy::default(),
            mirror_upstream: true,
        }
    }
}

/// Where requests matching it go, and how. Routes are tried in order; the
/// first whose conditions all hold takes the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject, InputObject)]
#[serde(default, rename_all = "camelCase")]
#[graphql(name = "AcquisitionRoute", input_name = "AcquisitionRouteInput")]
pub struct AcquisitionRoute {
    pub name: String,
    pub enabled: bool,
    /// `MOVIE` and/or `SERIES`; empty for both.
    pub kinds: Vec<WorkKind>,
    /// Null for either.
    pub quality: Option<RequestQuality>,
    /// True for anime only, false for anything but; null for either.
    pub anime: Option<bool>,
    /// ISO 639-1 original languages; empty for any.
    pub languages: Vec<String>,
    /// Requests aimed at this library; null for any.
    pub library_id: Option<LibraryId>,
    /// Requests from these users; empty for anyone.
    pub users: Vec<UserId>,
    pub plugin_id: String,
    pub connection_id: String,
    /// Search at once; null leaves it to the connection's default.
    pub search_now: Option<bool>,
    /// The connection's own options, by the keys it describes them under;
    /// one left out is its default.
    pub options: Vec<OptionValue>,
}

impl Default for AcquisitionRoute {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            kinds: Vec::new(),
            quality: None,
            anime: None,
            languages: Vec::new(),
            library_id: None,
            users: Vec::new(),
            plugin_id: String::new(),
            connection_id: String::new(),
            search_now: None,
            options: Vec::new(),
        }
    }
}

/// What a route is matched against.
#[derive(Debug, Clone, Copy)]
pub struct RouteQuery<'a> {
    pub kind: WorkKind,
    pub quality: RequestQuality,
    pub anime: bool,
    pub language: Option<&'a str>,
    pub library: Option<LibraryId>,
    pub user: Option<UserId>,
}

impl AcquisitionRoute {
    pub fn matches(&self, q: &RouteQuery<'_>) -> bool {
        self.enabled
            && (self.kinds.is_empty() || self.kinds.contains(&q.kind))
            && self.quality.is_none_or(|quality| quality == q.quality)
            && self.anime.is_none_or(|anime| anime == q.anime)
            && (self.languages.is_empty()
                || q.language
                    .is_some_and(|l| self.languages.iter().any(|x| x.eq_ignore_ascii_case(l))))
            && self.library_id.is_none_or(|l| q.library == Some(l))
            && (self.users.is_empty() || q.user.is_some_and(|u| self.users.contains(&u)))
    }

    /// The route's options, with a permitted requester's choices over them.
    pub fn options_with(&self, chosen: Option<&RequestOptions>) -> RequestOptions {
        let base = RequestOptions {
            search_now: self.search_now,
            values: self.options.clone(),
        };
        match chosen {
            Some(chosen) => base.overlaid(chosen),
            None => base.overlaid(&RequestOptions::default()),
        }
    }
}

/// The routes in `routes` that take `q`, in order: the first whose
/// connection can serve it gets it.
pub fn routes<'a>(routes: &'a [AcquisitionRoute], q: &RouteQuery<'_>) -> Vec<&'a AcquisitionRoute> {
    routes.iter().filter(|r| r.matches(q)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(kind: WorkKind, quality: RequestQuality, anime: bool) -> RouteQuery<'static> {
        RouteQuery {
            kind,
            quality,
            anime,
            language: Some("ja"),
            library: None,
            user: None,
        }
    }

    #[test]
    fn the_first_route_whose_conditions_hold_takes_a_request() {
        let all = vec![
            AcquisitionRoute {
                name: "Anime".into(),
                kinds: vec![WorkKind::Series],
                anime: Some(true),
                plugin_id: "sonarr".into(),
                connection_id: "anime".into(),
                ..Default::default()
            },
            AcquisitionRoute {
                name: "4K".into(),
                quality: Some(RequestQuality::Uhd),
                plugin_id: "radarr".into(),
                connection_id: "uhd".into(),
                ..Default::default()
            },
            AcquisitionRoute {
                name: "Anything".into(),
                plugin_id: "seerr".into(),
                connection_id: "main".into(),
                ..Default::default()
            },
        ];
        let pick = |q| routes(&all, &q).first().map(|r| r.connection_id.clone());
        assert_eq!(
            pick(query(WorkKind::Series, RequestQuality::Standard, true)),
            Some("anime".into())
        );
        assert_eq!(
            pick(query(WorkKind::Movie, RequestQuality::Uhd, false)),
            Some("uhd".into())
        );
        assert_eq!(
            pick(query(WorkKind::Series, RequestQuality::Standard, false)),
            Some("main".into())
        );
    }

    #[test]
    fn overrides_win_and_unlimited_drops_quotas() {
        let defaults = RequestPolicy {
            movie_quota: Some(5),
            ..Default::default()
        };
        let user = RequestPolicyOverride {
            request_uhd: Some(true),
            auto_approve_movies: Some(true),
            unlimited: Some(true),
            ..Default::default()
        };
        let policy = defaults.with(&user);
        assert!(policy.may_request(WorkKind::Movie, RequestQuality::Uhd));
        assert!(policy.auto_approves(WorkKind::Movie, RequestQuality::Standard));
        assert!(!policy.auto_approves(WorkKind::Movie, RequestQuality::Uhd));
        assert_eq!(policy.quota(WorkKind::Movie), None);
        assert_eq!(defaults.quota(WorkKind::Movie), Some(5));
        assert!(!defaults.may_request(WorkKind::Movie, RequestQuality::Uhd));
    }

    #[test]
    fn a_requesters_choices_override_the_routes() {
        let value = |key: &str, values: &[&str]| OptionValue {
            key: key.into(),
            values: values.iter().map(|v| (*v).to_string()).collect(),
        };
        let route = AcquisitionRoute {
            options: vec![value("profile", &["HD-1080p"]), value("tags", &["noflex"])],
            search_now: Some(true),
            ..Default::default()
        };
        let chosen = RequestOptions {
            values: vec![value("profile", &["Ultra"]), value("server", &[])],
            ..Default::default()
        };
        let options = route.options_with(Some(&chosen));
        assert_eq!(options.get("profile"), Some(&["Ultra".to_string()][..]));
        assert_eq!(options.get("tags"), Some(&["noflex".to_string()][..]));
        assert_eq!(
            options.get("server"),
            None,
            "an empty choice is the default"
        );
        assert_eq!(options.search_now, Some(true));
    }
}
