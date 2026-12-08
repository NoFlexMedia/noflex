// SPDX-License-Identifier: AGPL-3.0-only
//
// Seerr's decisions, as pure functions of its JSON: which server and user a
// request goes in under, what a POST's answer means, which existing request
// a duplicate is, what state a request is in, and how Seerr's own requests
// read as NoFlex's. Seerr, Jellyseerr and Overseerr share this API.

use serde_json::{Value, json};

use crate::common::{
    self, Choice, Download, Error, IdKind, ItemState, Ref, State, Status, array, downloads_state,
};

/// Seerr's `MediaRequestStatus`.
pub mod request_status {
    pub const PENDING: i64 = 1;
    pub const APPROVED: i64 = 2;
    pub const DECLINED: i64 = 3;
    pub const FAILED: i64 = 4;
    pub const COMPLETED: i64 = 5;
}

/// Seerr's `MediaStatus`. Overseerr stops at `AVAILABLE`; Seerr and
/// Jellyseerr add `BLOCKLISTED` and `DELETED`.
pub mod media_status {
    pub const UNKNOWN: i64 = 1;
    pub const PENDING: i64 = 2;
    pub const PROCESSING: i64 = 3;
    pub const PARTIALLY_AVAILABLE: i64 = 4;
    pub const AVAILABLE: i64 = 5;
    pub const BLOCKLISTED: i64 = 6;
    pub const DELETED: i64 = 7;
}

/// The permission bits `describe` and user creation need.
pub mod permission {
    pub const ADMIN: i64 = 2;
    pub const MANAGE_USERS: i64 = 8;
    pub const MANAGE_REQUESTS: i64 = 16;
    pub const REQUEST: i64 = 32;
}

/// A film or a series, as Seerr's `mediaType` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Movie,
    Tv,
}

impl MediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "movie" => Some(Self::Movie),
            "tv" => Some(Self::Tv),
            _ => None,
        }
    }

    /// The *arr behind it, as Seerr's `/service/<kind>` names it.
    pub fn service(self) -> ServerKind {
        match self {
            Self::Movie => ServerKind::Radarr,
            Self::Tv => ServerKind::Sonarr,
        }
    }
}

/// The TMDb id Seerr keys everything by: `movie/603` for a film,
/// `tv/1399` for a series.
pub fn tmdb_id(media: MediaType, ids: &[(IdKind, String)]) -> Result<i64, Error> {
    let prefix = media.as_str();
    common::find_id(ids, IdKind::Tmdb, &[prefix]).ok_or_else(|| {
        Error::BadInput(format!(
            "Seerr needs the title's TMDb id (`{prefix}/<id>`), and this title has none."
        ))
    })
}

/// A Radarr or Sonarr server Seerr sends requests to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerKind {
    Radarr,
    Sonarr,
}

impl ServerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Radarr => "radarr",
            Self::Sonarr => "sonarr",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub kind: ServerKind,
    /// Seerr's id; 0 is a real server.
    pub id: i64,
    pub name: String,
    pub is_4k: bool,
    pub is_default: bool,
}

impl Server {
    /// The `upstream-server` id: Radarr and Sonarr ids overlap, so it
    /// names the kind too.
    pub fn key(&self) -> String {
        format!("{}/{}", self.kind.as_str(), self.id)
    }
}

/// `GET /service/radarr` or `/service/sonarr`.
pub fn servers(kind: ServerKind, list: &Value) -> Vec<Server> {
    array(list)
        .filter_map(|s| {
            Some(Server {
                kind,
                id: s.get("id")?.as_i64()?,
                name: s
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                is_4k: s.get("is4k").and_then(Value::as_bool).unwrap_or(false),
                is_default: s.get("isDefault").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// A server id as a request or a connection names it: `radarr/0` or `0`.
pub fn parse_server(raw: &str, kind: ServerKind) -> Option<i64> {
    let raw = raw.trim();
    let id = match raw.split_once('/') {
        Some((k, id)) if k.eq_ignore_ascii_case(kind.as_str()) => id,
        Some(_) => return None,
        None => raw,
    };
    id.parse().ok().filter(|id| *id >= 0)
}

/// The server a request goes to: `None` leaves it to Seerr's default. Seerr
/// quietly sends a request with an unknown server, or one of the other
/// quality, to its default, so both are refused here.
pub fn choose_server(
    servers: &[Server],
    wanted: Option<&str>,
    kind: ServerKind,
    is_4k: bool,
) -> Result<Option<i64>, Error> {
    let label = |four_k: bool| {
        format!(
            "{}{}",
            if four_k { "4K " } else { "" },
            match kind {
                ServerKind::Radarr => "Radarr",
                ServerKind::Sonarr => "Sonarr",
            }
        )
    };
    if !servers.iter().any(|s| s.kind == kind && s.is_4k == is_4k) {
        return Err(Error::BadInput(format!(
            "Seerr has no {} server.",
            label(is_4k)
        )));
    }
    let Some(wanted) = wanted else {
        return Ok(None);
    };
    let id = parse_server(wanted, kind).ok_or_else(|| {
        Error::BadInput(format!("`{wanted}` isn't a {} server id.", label(is_4k)))
    })?;
    let server = servers
        .iter()
        .find(|s| s.kind == kind && s.id == id)
        .ok_or_else(|| {
            Error::BadInput(format!(
                "Seerr has no {} server {id}.",
                label(false).trim_start_matches("4K ")
            ))
        })?;
    if server.is_4k != is_4k {
        return Err(Error::BadInput(format!(
            "Seerr's server `{}` isn't a {} server.",
            server.name,
            label(is_4k)
        )));
    }
    Ok(Some(id))
}

/// The server whose profiles, folders and tags a request's choices are
/// read against: the chosen one, else Seerr's default for the quality.
pub fn details_server(
    servers: &[Server],
    chosen: Option<i64>,
    kind: ServerKind,
    is_4k: bool,
) -> Option<i64> {
    chosen.or_else(|| {
        servers
            .iter()
            .find(|s| s.kind == kind && s.is_4k == is_4k && s.is_default)
            .map(|s| s.id)
    })
}

/// A server's profiles, root folders and tags, from
/// `GET /service/<kind>/<id>`, with the ones Seerr sends a request that
/// names none of them with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerDetails {
    pub profiles: Vec<Choice>,
    pub root_folders: Vec<Choice>,
    pub tags: Vec<Choice>,
    pub default_profile: Option<String>,
    pub default_root: Option<String>,
    pub default_tags: Vec<String>,
}

pub fn server_details(details: &Value) -> ServerDetails {
    let empty = Value::Null;
    let server = details.get("server").unwrap_or(&empty);
    ServerDetails {
        default_profile: int(server, "activeProfileId").map(|id| id.to_string()),
        default_root: text(server, "activeDirectory"),
        default_tags: array(server.get("activeTags").unwrap_or(&empty))
            .filter_map(Value::as_i64)
            .map(|id| id.to_string())
            .collect(),
        profiles: array(details.get("profiles").unwrap_or(&empty))
            .filter_map(|p| {
                Some(Choice {
                    id: p.get("id")?.as_i64()?.to_string(),
                    name: p.get("name")?.as_str()?.to_string(),
                    detail: None,
                })
            })
            .collect(),
        root_folders: array(details.get("rootFolders").unwrap_or(&empty))
            .filter_map(|f| {
                let path = f.get("path")?.as_str()?.to_string();
                Some(Choice {
                    id: path.clone(),
                    name: path,
                    detail: f
                        .get("freeSpace")
                        .and_then(Value::as_u64)
                        .map(|free| format!("{} free", common::human_bytes(free))),
                })
            })
            .collect(),
        tags: array(details.get("tags").unwrap_or(&empty))
            .filter_map(|t| {
                Some(Choice {
                    id: t.get("id")?.as_i64()?.to_string(),
                    name: t.get("label")?.as_str()?.to_string(),
                    detail: None,
                })
            })
            .collect(),
    }
}

/// The keys of the options a Seerr connection offers.
pub const SERVER: &str = "server";
pub const PROFILE: &str = "profile";
pub const ROOT_FOLDER: &str = "root-folder";
pub const TAGS: &str = "tags";

/// The WIT's `option-choice`, off the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionChoice {
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
    /// Offered only for requests this kind of server takes.
    pub kind: ServerKind,
    pub is_4k: bool,
    /// The server key a profile, folder or tag belongs to.
    pub parent: Option<String>,
    pub is_default: bool,
}

/// The WIT's `option-field`, off the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionField {
    pub key: &'static str,
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub multi: bool,
    pub depends_on: Option<&'static str>,
    pub choices: Vec<OptionChoice>,
}

/// The keys of the servers a request that names none goes to, one per kind
/// and quality: the connection's default where it fits, else Seerr's.
pub fn default_servers(
    servers: &[Server],
    configured: &[(ServerKind, bool, Option<String>)],
) -> Vec<String> {
    let mut keys = Vec::new();
    for kind in [ServerKind::Radarr, ServerKind::Sonarr] {
        for is_4k in [false, true] {
            let wanted = configured
                .iter()
                .find(|(k, q, _)| *k == kind && *q == is_4k)
                .and_then(|(_, _, wanted)| wanted.as_deref());
            let chosen = choose_server(servers, wanted, kind, is_4k).ok().flatten();
            if let Some(id) = details_server(servers, chosen, kind, is_4k) {
                keys.push(format!("{}/{id}", kind.as_str()));
            }
        }
    }
    keys
}

/// What a Seerr connection offers: a server behind it, then the profile,
/// folder and tags of the chosen server. `servers` pairs each server with
/// its details; `defaults` is [`default_servers`].
pub fn options(servers: &[(Server, ServerDetails)], defaults: &[String]) -> Vec<OptionField> {
    let of_server = |server: &Server,
                     choices: &[Choice],
                     is_default: &dyn Fn(&Choice) -> bool|
     -> Vec<OptionChoice> {
        choices
            .iter()
            .map(|c| OptionChoice {
                value: c.id.clone(),
                label: c.name.clone(),
                detail: c.detail.clone(),
                kind: server.kind,
                is_4k: server.is_4k,
                parent: Some(server.key()),
                is_default: is_default(c),
            })
            .collect()
    };
    let norm = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    let mut profiles = Vec::new();
    let mut folders = Vec::new();
    let mut tags = Vec::new();
    for (server, details) in servers {
        profiles.extend(of_server(server, &details.profiles, &|c| {
            details.default_profile.as_deref() == Some(c.id.as_str())
        }));
        folders.extend(of_server(server, &details.root_folders, &|c| {
            details
                .default_root
                .as_deref()
                .is_some_and(|d| norm(d) == norm(&c.id))
        }));
        tags.extend(of_server(server, &details.tags, &|c| {
            details.default_tags.contains(&c.id)
        }));
    }
    let server = OptionField {
        key: SERVER,
        label: "Server",
        description: Some("The Radarr or Sonarr server behind Seerr that fetches it."),
        multi: false,
        depends_on: None,
        choices: servers
            .iter()
            .map(|(server, _)| OptionChoice {
                value: server.key(),
                label: server.name.clone(),
                detail: None,
                kind: server.kind,
                is_4k: server.is_4k,
                parent: None,
                is_default: defaults.contains(&server.key()),
            })
            .collect(),
    };
    let dependent = |key, label, multi, choices| OptionField {
        key,
        label,
        description: None,
        multi,
        depends_on: Some(SERVER),
        choices,
    };
    vec![
        server,
        dependent(PROFILE, "Quality profile", false, profiles),
        dependent(ROOT_FOLDER, "Root folder", false, folders),
        dependent(TAGS, "Tags", true, tags),
    ]
}

/// Whether a server a request chose is one for its kind and quality. One
/// that isn't was chosen for other requests (a route for films and series
/// alike), so it and the profile, folder and tags chosen under it don't
/// apply. An id Seerr doesn't have does: [`choose_server`] refuses it.
pub fn server_applies(servers: &[Server], raw: &str, kind: ServerKind, is_4k: bool) -> bool {
    parse_server(raw, kind).is_some_and(|id| {
        servers
            .iter()
            .find(|s| s.kind == kind && s.id == id)
            .is_none_or(|s| s.is_4k == is_4k)
    })
}

/// What a request overrides of the server's own defaults; Seerr applies its
/// server's (and its override rules') for whatever is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    pub profile_id: Option<i64>,
    pub root_folder: Option<String>,
    pub tags: Option<Vec<i64>>,
}

pub fn overrides(
    details: &ServerDetails,
    profile: Option<&str>,
    root: Option<&str>,
    tags: &[String],
) -> Result<Overrides, Error> {
    let profile_id = profile
        .map(|p| {
            common::resolve_profile(&details.profiles, p).ok_or_else(|| {
                Error::BadInput(format!("Seerr's server has no quality profile `{p}`."))
            })
        })
        .transpose()?;
    let norm = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    let root_folder = root
        .map(|r| {
            details
                .root_folders
                .iter()
                .find(|f| norm(&f.id) == norm(r))
                .map(|f| f.id.clone())
                .ok_or_else(|| Error::BadInput(format!("Seerr's server has no root folder `{r}`.")))
        })
        .transpose()?;
    let tags = if tags.is_empty() {
        None
    } else {
        Some(common::resolve_tags(&details.tags, tags, "Seerr's server")?)
    };
    Ok(Overrides {
        profile_id,
        root_folder,
        tags,
    })
}

/// What a request needs from NoFlex's requester to find their Seerr user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requester {
    pub username: String,
    pub email: Option<String>,
}

/// The users in a `GET /user?q=` page.
fn users(page: &Value) -> impl Iterator<Item = &Value> {
    array(page.get("results").unwrap_or(page))
}

/// The user whose email is `email`, ignoring case.
pub fn user_by_email(page: &Value, email: &str) -> Option<i64> {
    let email = email.trim();
    users(page)
        .find(|u| {
            u.get("email")
                .and_then(Value::as_str)
                .is_some_and(|e| e.trim().eq_ignore_ascii_case(email))
        })
        .and_then(|u| u.get("id")?.as_i64())
}

/// The one user whose Seerr, Plex or Jellyfin username is `username`,
/// ignoring case; two such users is no match.
pub fn user_by_username(page: &Value, username: &str) -> Option<i64> {
    let username = username.trim();
    if username.is_empty() {
        return None;
    }
    let mut found = users(page).filter(|u| {
        ["username", "plexUsername", "jellyfinUsername"]
            .iter()
            .any(|k| {
                u.get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.trim().eq_ignore_ascii_case(username))
            })
    });
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    first.get("id")?.as_i64()
}

/// What to POST to `/user` for a requester with no Seerr account, or
/// `None` without an email (Seerr keys local users by it). The password is
/// random and never shown: the person signs in through Seerr's own
/// password reset or a linked Plex or Jellyfin account, and Seerr sends no
/// email for an account made with one.
pub fn new_user(requester: &Requester, password: &str) -> Option<Value> {
    let email = requester.email.as_deref()?.trim();
    if email.is_empty() || !email.contains('@') {
        return None;
    }
    Some(json!({
        "email": email,
        "username": requester.username,
        "password": password,
        "permissions": permission::REQUEST,
    }))
}

/// The `POST /request` body.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestPlan {
    pub media: MediaType,
    pub tmdb_id: i64,
    pub tvdb_id: Option<i64>,
    /// Empty for a film or every season.
    pub seasons: Vec<u32>,
    pub is_4k: bool,
    pub server: Option<i64>,
    pub overrides: Overrides,
    pub user_id: Option<i64>,
}

pub fn request_body(plan: &RequestPlan) -> Value {
    let mut body = json!({
        "mediaType": plan.media.as_str(),
        "mediaId": plan.tmdb_id,
        "is4k": plan.is_4k,
    });
    if plan.media == MediaType::Tv {
        body["seasons"] = if plan.seasons.is_empty() {
            json!("all")
        } else {
            json!(plan.seasons)
        };
        if let Some(tvdb) = plan.tvdb_id {
            body["tvdbId"] = json!(tvdb);
        }
    }
    if let Some(server) = plan.server {
        body["serverId"] = json!(server);
    }
    if let Some(profile) = plan.overrides.profile_id {
        body["profileId"] = json!(profile);
    }
    if let Some(root) = &plan.overrides.root_folder {
        body["rootFolder"] = json!(root);
    }
    if let Some(tags) = &plan.overrides.tags {
        body["tags"] = json!(tags);
    }
    if let Some(user) = plan.user_id {
        body["userId"] = json!(user);
    }
    body
}

/// The `PUT /request/<id>` body that makes a request Seerr holds ask for
/// what `plan` does: its server, profile, folder, tags and seasons. The
/// requester, title and quality stay Seerr's. Seerr takes no `all` here,
/// so a whole series names its seasons: `every`.
pub fn edit_body(plan: &RequestPlan, every: &[u32]) -> Value {
    let mut body = json!({ "mediaType": plan.media.as_str() });
    if plan.media == MediaType::Tv {
        body["seasons"] = if plan.seasons.is_empty() {
            json!(every)
        } else {
            json!(plan.seasons)
        };
    }
    if let Some(server) = plan.server {
        body["serverId"] = json!(server);
    }
    if let Some(profile) = plan.overrides.profile_id {
        body["profileId"] = json!(profile);
    }
    if let Some(root) = &plan.overrides.root_folder {
        body["rootFolder"] = json!(root);
    }
    if let Some(tags) = &plan.overrides.tags {
        body["tags"] = json!(tags);
    }
    body
}

/// A series' numbered seasons, from its `GET /tv/<id>` details: what a
/// whole-series request names when it's edited.
pub fn numbered_seasons(details: &Value) -> Vec<u32> {
    let mut seasons: Vec<u32> = common::array(details.get("seasons").unwrap_or(&Value::Null))
        .filter_map(|s| s.get("seasonNumber")?.as_u64())
        .filter_map(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
        .collect();
    seasons.sort_unstable();
    seasons.dedup();
    seasons
}

/// Whether an edit can be Seerr's own edit of the request `reference`
/// names: one it holds, at the same quality (Seerr's edit keeps a
/// request's quality, so a change of it withdraws the request and makes
/// it again).
pub fn edits_in_place(reference: &Ref, is_4k: bool) -> bool {
    reference.kind == "request" && reference.attr("4k") == Some(if is_4k { "1" } else { "0" })
}

/// What a `POST /request` answer means.
#[derive(Debug, Clone, PartialEq)]
pub enum Posted {
    /// 201, with the new request's id.
    Created(i64),
    /// 409: an open request already covers it.
    Duplicate(String),
    /// 202: every season asked for is requested or there already.
    NothingToRequest(String),
    /// 403: the user may not request it (or it's blocklisted, or over quota).
    Refused(String),
    Failed(Error),
}

pub fn posted(status: u16, body: &[u8]) -> Posted {
    let message = || common::error_message(body).unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        201 | 200 => serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| v.get("id")?.as_i64())
            .map_or_else(
                || {
                    Posted::Failed(Error::Internal(
                        "Seerr accepted the request but didn't say its id".into(),
                    ))
                },
                Posted::Created,
            ),
        202 => Posted::NothingToRequest(message()),
        409 => Posted::Duplicate(message()),
        403 => Posted::Refused(message()),
        _ => Posted::Failed(match common::check_status("Seerr", status, None, body) {
            Err(e) => e,
            Ok(()) => Error::Internal(format!("Seerr answered {status}")),
        }),
    }
}

fn seasons_of(request: &Value) -> Vec<u32> {
    array(request.get("seasons").unwrap_or(&Value::Null))
        .filter_map(|s| s.get("seasonNumber")?.as_u64())
        .filter_map(|n| u32::try_from(n).ok())
        .collect()
}

fn int(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(Value::as_i64)
}

/// The open request a duplicate or a lost answer was, from a title's
/// `mediaInfo.requests`: same quality, not declined, covering a requested
/// season (any, for a film or every season), preferring the requester's
/// own, then the newest.
pub fn existing_request(
    media_info: &Value,
    is_4k: bool,
    seasons: &[u32],
    user: Option<i64>,
) -> Option<i64> {
    let candidates = array(media_info.get("requests").unwrap_or(&Value::Null)).filter(|r| {
        r.get("is4k").and_then(Value::as_bool).unwrap_or(false) == is_4k
            && int(r, "status") != Some(request_status::DECLINED)
            && (seasons.is_empty() || seasons_of(r).iter().any(|s| seasons.contains(s)))
    });
    let mine =
        |r: &&Value| user.is_some() && r.get("requestedBy").and_then(|u| int(u, "id")) == user;
    let mut best: Option<(&Value, bool)> = None;
    for request in candidates {
        let is_mine = mine(&request);
        let better = match best {
            None => true,
            Some((current, current_mine)) => {
                (is_mine && !current_mine)
                    || (is_mine == current_mine && int(request, "id") > int(current, "id"))
            }
        };
        if better {
            best = Some((request, is_mine));
        }
    }
    best.and_then(|(r, _)| int(r, "id"))
}

/// The ref of a Seerr request.
pub fn request_ref(id: i64, media: MediaType, tmdb_id: i64, is_4k: bool) -> Ref {
    Ref::new("request", id)
        .with("type", media.as_str())
        .with("tmdb", tmdb_id)
        .with("4k", u8::from(is_4k))
}

/// The ref of a title Seerr had nothing left to request for: the state is
/// its media's.
pub fn media_ref(media: MediaType, tmdb_id: i64, is_4k: bool) -> Ref {
    Ref::new("media", tmdb_id)
        .with("type", media.as_str())
        .with("4k", u8::from(is_4k))
}

/// The ref a request in a Seerr answer has.
pub fn ref_of_request(request: &Value) -> Option<Ref> {
    let media = request.get("media")?;
    Some(request_ref(
        int(request, "id")?,
        MediaType::parse(
            request
                .get("type")
                .or_else(|| media.get("mediaType"))?
                .as_str()?,
        )?,
        int(media, "tmdbId")?,
        request
            .get("is4k")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ))
}

/// Seerr's page for a title, where an administrator manages its requests.
pub fn title_url(site: &str, media: MediaType, tmdb_id: i64) -> String {
    format!("{site}/{}/{tmdb_id}", media.as_str())
}

/// The downloads in a media's `downloadStatus` (or `downloadStatus4k`),
/// once per download (a season pack lists every episode), in requested
/// seasons only when the request named some.
pub fn downloads(media: &Value, is_4k: bool, seasons: &[u32]) -> Vec<Download> {
    let key = if is_4k {
        "downloadStatus4k"
    } else {
        "downloadStatus"
    };
    let mut out: Vec<(String, Download)> = Vec::new();
    for item in array(media.get(key).unwrap_or(&Value::Null)) {
        let episode = item.get("episode");
        let season = episode
            .and_then(|e| e.get("seasonNumber"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        if !seasons.is_empty() && season.is_some_and(|s| !seasons.contains(&s)) {
            continue;
        }
        let number = episode
            .and_then(|e| e.get("episodeNumber"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        let id = item
            .get("downloadId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some((_, existing)) = out.iter_mut().find(|(k, _)| !id.is_empty() && *k == id) {
            if existing.season != season {
                existing.season = None;
            }
            existing.episode = None;
            continue;
        }
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let state = common::item_state(status, "");
        let size = item
            .get("size")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0)
            .map(|s| s as u64);
        let left = item
            .get("sizeLeft")
            .and_then(Value::as_f64)
            .map(|s| s.max(0.0) as u64);
        let progress = match (size, left) {
            (Some(size), Some(left)) => (size.saturating_sub(left) as f64 / size as f64) as f32,
            _ => 0.0,
        };
        out.push((
            id,
            Download {
                title: item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Download")
                    .to_string(),
                progress: progress.clamp(0.0, 1.0),
                size_bytes: size,
                remaining_bytes: size.and(left),
                eta_seconds: item
                    .get("timeLeft")
                    .and_then(Value::as_str)
                    .and_then(common::timespan_secs),
                message: None,
                failed: state == ItemState::Failed,
                season,
                episode: number,
                state,
            },
        ));
    }
    out.into_iter().map(|(_, d)| d).collect()
}

/// Seasons whose (4K) status is available.
pub fn complete_seasons(media: &Value, is_4k: bool) -> Vec<u32> {
    let key = if is_4k { "status4k" } else { "status" };
    array(media.get("seasons").unwrap_or(&Value::Null))
        .filter(|s| int(s, key) == Some(media_status::AVAILABLE))
        .filter_map(|s| s.get("seasonNumber")?.as_u64())
        .filter_map(|n| u32::try_from(n).ok())
        .collect()
}

/// The state of an approved request, or of a title with no request, from
/// its media. A request Seerr calls completed whose media was since
/// deleted is missing, not available.
pub fn media_state(
    media: &Value,
    is_4k: bool,
    seasons: &[u32],
) -> (State, Option<f32>, Vec<Download>, Option<String>) {
    let key = if is_4k { "status4k" } else { "status" };
    let status = int(media, key).unwrap_or(media_status::UNKNOWN);
    let downloads = downloads(media, is_4k, seasons);
    let from_downloads = downloads_state(&downloads, false);
    let (progress, message) = from_downloads
        .as_ref()
        .map(|(_, p, m)| (*p, m.clone()))
        .unwrap_or((None, None));
    match status {
        media_status::DELETED => {
            return (
                State::Missing,
                None,
                downloads,
                Some("It was deleted from the server Seerr sent it to.".into()),
            );
        }
        media_status::BLOCKLISTED => {
            return (
                State::DeclinedUpstream,
                None,
                downloads,
                Some("It's blocklisted in Seerr.".into()),
            );
        }
        _ => {}
    }
    if !seasons.is_empty() {
        let season_states: Vec<i64> = seasons
            .iter()
            .map(|n| {
                array(media.get("seasons").unwrap_or(&Value::Null))
                    .find(|s| s.get("seasonNumber").and_then(Value::as_u64) == Some(u64::from(*n)))
                    .and_then(|s| int(s, key))
                    .unwrap_or(media_status::UNKNOWN)
            })
            .collect();
        if season_states.iter().all(|s| *s == media_status::AVAILABLE) {
            return (State::Available, None, downloads, None);
        }
        if season_states.iter().any(|s| {
            matches!(
                *s,
                media_status::AVAILABLE | media_status::PARTIALLY_AVAILABLE
            )
        }) {
            return (State::PartiallyAvailable, progress, downloads, message);
        }
    }
    let state = match status {
        media_status::AVAILABLE if seasons.is_empty() => State::Available,
        media_status::PARTIALLY_AVAILABLE if seasons.is_empty() => State::PartiallyAvailable,
        _ => match &from_downloads {
            Some((state, _, _)) => *state,
            None if matches!(
                status,
                media_status::PROCESSING
                    | media_status::PARTIALLY_AVAILABLE
                    | media_status::AVAILABLE
            ) =>
            {
                State::Searching
            }
            None => State::Submitted,
        },
    };
    (state, progress, downloads, message)
}

/// A request's status from `GET /request/<id>`. `seasons` scopes a series'
/// state: the query's, else the request's own.
pub fn request_state(site: &str, request: &Value, seasons: &[u32]) -> Result<Status, Error> {
    let reference = ref_of_request(request)
        .ok_or_else(|| Error::Internal("Seerr answered a request without its media".into()))?;
    let media = request.get("media").unwrap_or(&Value::Null);
    let is_4k = reference.attr("4k") == Some("1");
    let media_type = reference
        .attr("type")
        .and_then(MediaType::parse)
        .unwrap_or(MediaType::Movie);
    let tmdb = reference
        .attr("tmdb")
        .and_then(|t| t.parse().ok())
        .unwrap_or(0);
    let own_seasons = seasons_of(request);
    let seasons = if seasons.is_empty() {
        own_seasons.as_slice()
    } else {
        seasons
    };
    let (state, progress, downloads, message) = match int(request, "status") {
        Some(request_status::PENDING) => (
            State::PendingUpstream,
            None,
            Vec::new(),
            Some("Waiting for approval in Seerr.".into()),
        ),
        Some(request_status::DECLINED) => (State::DeclinedUpstream, None, Vec::new(), None),
        Some(request_status::FAILED) => (
            State::Failed,
            None,
            Vec::new(),
            Some("Seerr couldn't send it to its server.".into()),
        ),
        _ => media_state(media, is_4k, seasons),
    };
    Ok(Status {
        upstream_ref: reference.to_string(),
        state,
        progress,
        downloads,
        message,
        complete_seasons: complete_seasons(media, is_4k),
        upstream_url: Some(title_url(site, media_type, tmdb)),
    })
}

/// A title's status from its `mediaInfo` when it has no request of this
/// request's to follow.
pub fn title_state(
    site: &str,
    reference: &Ref,
    media_info: Option<&Value>,
    seasons: &[u32],
) -> Status {
    let is_4k = reference.attr("4k") == Some("1");
    let media_type = reference
        .attr("type")
        .and_then(MediaType::parse)
        .unwrap_or(MediaType::Movie);
    let (state, progress, downloads, message) = match media_info {
        Some(media) => media_state(media, is_4k, seasons),
        None => (
            State::Missing,
            None,
            Vec::new(),
            Some("Seerr no longer has this title.".into()),
        ),
    };
    Status {
        upstream_ref: reference.to_string(),
        state,
        progress,
        downloads,
        message,
        complete_seasons: media_info
            .map(|m| complete_seasons(m, is_4k))
            .unwrap_or_default(),
        upstream_url: Some(title_url(site, media_type, reference.id)),
    }
}

/// The state of a request Seerr no longer has.
pub fn missing(reference: &str) -> Status {
    Status {
        upstream_ref: reference.to_string(),
        state: State::Missing,
        progress: None,
        downloads: Vec::new(),
        message: Some("Seerr no longer has this request.".into()),
        complete_seasons: Vec::new(),
        upstream_url: None,
    }
}

/// What `inspect` says of a title from its `mediaInfo`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inspection {
    pub managed: bool,
    pub monitored: bool,
    pub upstream_ref: Option<String>,
    pub complete_seasons: Vec<u32>,
    pub monitored_seasons: Vec<u32>,
    pub requested: bool,
}

/// `inspect` from a title's `mediaInfo`, for its 4K copy or the other.
pub fn inspect(
    media: MediaType,
    tmdb_id: i64,
    media_info: Option<&Value>,
    is_4k: bool,
) -> Inspection {
    let Some(info) = media_info else {
        return Inspection::default();
    };
    let status =
        int(info, if is_4k { "status4k" } else { "status" }).unwrap_or(media_status::UNKNOWN);
    let open: Vec<&Value> = array(info.get("requests").unwrap_or(&Value::Null))
        .filter(|r| r.get("is4k").and_then(Value::as_bool).unwrap_or(false) == is_4k)
        .filter(|r| {
            matches!(
                int(r, "status"),
                Some(request_status::PENDING | request_status::APPROVED)
            )
        })
        .collect();
    let newest = open.iter().filter_map(|r| int(r, "id")).max();
    let mut monitored_seasons: Vec<u32> = open.iter().flat_map(|r| seasons_of(r)).collect();
    monitored_seasons.sort_unstable();
    monitored_seasons.dedup();
    Inspection {
        managed: !matches!(
            status,
            media_status::UNKNOWN | media_status::DELETED | media_status::BLOCKLISTED
        ),
        monitored: open
            .iter()
            .any(|r| int(r, "status") == Some(request_status::APPROVED)),
        upstream_ref: newest.map(|id| request_ref(id, media, tmdb_id, is_4k).to_string()),
        complete_seasons: complete_seasons(info, is_4k),
        monitored_seasons,
        requested: !open.is_empty(),
    }
}

/// A request made in Seerr, as NoFlex reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Mirrored {
    pub upstream_ref: String,
    pub media: MediaType,
    pub ids: Vec<(IdKind, String)>,
    pub seasons: Vec<u32>,
    pub is_4k: bool,
    pub requester: Option<MirroredUser>,
    pub requested_at: String,
    pub state: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroredUser {
    pub id: String,
    pub username: String,
    pub name: String,
    pub email: Option<String>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn mirrored(request: &Value) -> Option<Mirrored> {
    let reference = ref_of_request(request)?;
    let media = request.get("media")?;
    let media_type = reference.attr("type").and_then(MediaType::parse)?;
    let tmdb = int(media, "tmdbId")?;
    let mut ids = vec![(IdKind::Tmdb, format!("{}/{tmdb}", media_type.as_str()))];
    if let Some(tvdb) = int(media, "tvdbId").filter(|id| *id > 0) {
        let prefix = if media_type == MediaType::Tv {
            "series"
        } else {
            "movies"
        };
        ids.push((IdKind::Tvdb, format!("{prefix}/{tvdb}")));
    }
    if let Some(imdb) = text(media, "imdbId") {
        ids.push((IdKind::Imdb, imdb));
    }
    let requester = request.get("requestedBy").and_then(|u| {
        let id = int(u, "id")?;
        let email = text(u, "email");
        let username = text(u, "username")
            .or_else(|| text(u, "plexUsername"))
            .or_else(|| text(u, "jellyfinUsername"))
            .or_else(|| email.clone())
            .unwrap_or_else(|| id.to_string());
        Some(MirroredUser {
            id: id.to_string(),
            name: text(u, "displayName").unwrap_or_else(|| username.clone()),
            username,
            email,
        })
    });
    Some(Mirrored {
        upstream_ref: reference.to_string(),
        media: media_type,
        ids,
        seasons: seasons_of(request),
        is_4k: reference.attr("4k") == Some("1"),
        requester,
        requested_at: text(request, "createdAt").unwrap_or_default(),
        state: int(request, "status").unwrap_or(request_status::PENDING),
    })
}

/// A page of `GET /request?sort=modified`, newest change first: the
/// requests changed since `since` (Unix seconds), and whether to read on.
pub fn page_since(page: &Value, since: Option<i64>) -> (Vec<Mirrored>, bool) {
    let mut out = Vec::new();
    let results: Vec<&Value> = array(page.get("results").unwrap_or(&Value::Null)).collect();
    for request in &results {
        let changed = text(request, "updatedAt").and_then(|t| common::unix_secs(&t));
        if let (Some(since), Some(changed)) = (since, changed)
            && changed < since
        {
            return (out, false);
        }
        if let Some(m) = mirrored(request) {
            out.push(m);
        }
    }
    let pages = page
        .get("pageInfo")
        .and_then(|p| int(p, "pages"))
        .unwrap_or(0);
    let current = page
        .get("pageInfo")
        .and_then(|p| int(p, "page"))
        .unwrap_or(pages);
    (out, !results.is_empty() && current < pages)
}

/// Warnings about the API key's user, from `GET /auth/me`.
pub fn key_warnings(me: &Value, create_users: bool) -> Vec<String> {
    let permissions = int(me, "permissions").unwrap_or(0);
    let has = |bit: i64| permissions & (permission::ADMIN | bit) != 0;
    let mut warnings = Vec::new();
    if !has(permission::MANAGE_REQUESTS) {
        warnings.push(
            "The API key's Seerr user can't manage requests, so requests it sends wait for \
             approval in Seerr and can't be retried or approved from NoFlex."
                .into(),
        );
    }
    if create_users && !has(permission::MANAGE_USERS) {
        warnings.push(
            "The API key's Seerr user can't manage users, so missing users can't be created."
                .into(),
        );
    }
    warnings
}

/// Warnings about the connection's default servers.
pub fn server_warnings(
    servers: &[Server],
    defaults: &[(ServerKind, bool, Option<String>)],
) -> Vec<String> {
    let mut warnings = Vec::new();
    for (kind, is_4k, wanted) in defaults {
        if let Some(wanted) = wanted
            && let Err(Error::BadInput(message)) =
                choose_server(servers, Some(wanted), *kind, *is_4k)
        {
            warnings.push(format!("The default server doesn't fit: {message}"));
        }
    }
    if servers.is_empty() {
        warnings.push("Seerr has no Radarr or Sonarr server, so it can't fetch anything.".into());
    }
    warnings
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const REQUEST_TV: &str = include_str!("../fixtures/request_tv.json");
    const REQUEST_MOVIE: &str = include_str!("../fixtures/request_movie.json");
    const TV_DETAILS: &str = include_str!("../fixtures/tv_details.json");
    const USERS: &str = include_str!("../fixtures/users.json");
    const RADARR_SERVERS: &str = include_str!("../fixtures/service_radarr.json");
    const SONARR_SERVERS: &str = include_str!("../fixtures/service_sonarr.json");
    const RADARR_DETAILS: &str = include_str!("../fixtures/service_radarr_0.json");
    const REQUESTS_PAGE: &str = include_str!("../fixtures/requests_page.json");
    const ME: &str = include_str!("../fixtures/auth_me.json");

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture parses")
    }

    fn all_servers() -> Vec<Server> {
        let mut list = servers(ServerKind::Radarr, &parse(RADARR_SERVERS));
        list.extend(servers(ServerKind::Sonarr, &parse(SONARR_SERVERS)));
        list
    }

    #[test]
    fn tmdb_ids_follow_the_media_type() {
        let ids = vec![
            (IdKind::Tmdb, "tv/1399".to_string()),
            (IdKind::Tvdb, "series/121361".to_string()),
        ];
        assert_eq!(tmdb_id(MediaType::Tv, &ids), Ok(1399));
        assert!(
            matches!(tmdb_id(MediaType::Movie, &ids), Err(Error::BadInput(m)) if m.contains("movie/"))
        );
    }

    #[test]
    fn servers_are_validated_because_seerr_falls_back_silently() {
        let list = all_servers();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].key(), "radarr/0");
        assert_eq!(
            choose_server(&list, None, ServerKind::Radarr, false),
            Ok(None)
        );
        // Id 0 is a real server, by id alone or with its kind.
        assert_eq!(
            choose_server(&list, Some("0"), ServerKind::Radarr, false),
            Ok(Some(0))
        );
        assert_eq!(
            choose_server(&list, Some("radarr/1"), ServerKind::Radarr, true),
            Ok(Some(1))
        );
        assert!(matches!(
            choose_server(&list, Some("1"), ServerKind::Radarr, false),
            Err(Error::BadInput(m)) if m.contains("isn't a Radarr server")
        ));
        assert!(choose_server(&list, Some("7"), ServerKind::Radarr, false).is_err());
        assert!(choose_server(&list, Some("sonarr/0"), ServerKind::Radarr, false).is_err());
        assert!(matches!(
            choose_server(&list, None, ServerKind::Sonarr, true),
            Err(Error::BadInput(m)) if m == "Seerr has no 4K Sonarr server."
        ));
        assert_eq!(
            details_server(&list, None, ServerKind::Radarr, false),
            Some(0)
        );
        assert_eq!(
            details_server(&list, None, ServerKind::Radarr, true),
            Some(1)
        );
    }

    #[test]
    fn options_hang_each_servers_choices_off_it() {
        let list = all_servers();
        let defaults = default_servers(
            &list,
            &[(ServerKind::Radarr, true, Some("radarr/7".into()))],
        );
        // A configured default Seerr lacks falls back to Seerr's own.
        assert_eq!(defaults, ["radarr/0", "radarr/1", "sonarr/0"]);
        let details = server_details(&parse(RADARR_DETAILS));
        let paired: Vec<(Server, ServerDetails)> = list
            .iter()
            .map(|s| {
                let details = if s.key() == "radarr/0" {
                    details.clone()
                } else {
                    ServerDetails::default()
                };
                (s.clone(), details)
            })
            .collect();
        let fields = options(&paired, &defaults);
        let keys: Vec<&str> = fields.iter().map(|f| f.key).collect();
        assert_eq!(keys, [SERVER, PROFILE, ROOT_FOLDER, TAGS]);
        let four_k = fields[0]
            .choices
            .iter()
            .find(|c| c.value == "radarr/1")
            .expect("4K server");
        assert!(four_k.is_4k && four_k.is_default && four_k.parent.is_none());
        assert!(fields[1..].iter().all(|f| f.depends_on == Some(SERVER)));
        let profiles = &fields[1].choices;
        assert_eq!(profiles.len(), 2);
        assert!(
            profiles
                .iter()
                .all(|c| c.parent.as_deref() == Some("radarr/0") && c.kind == ServerKind::Radarr)
        );
        // Seerr's own server settings say what it sends with nothing chosen.
        let marked = |f: &OptionField| {
            f.choices
                .iter()
                .filter(|c| c.is_default)
                .map(|c| c.value.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(&fields[1]), ["4"]);
        assert_eq!(marked(&fields[2]), ["/movies"]);
        assert!(marked(&fields[3]).is_empty());
        assert!(fields[3].multi);
    }

    #[test]
    fn a_server_chosen_for_other_requests_doesnt_apply() {
        let list = all_servers();
        assert!(server_applies(&list, "radarr/0", ServerKind::Radarr, false));
        assert!(!server_applies(
            &list,
            "radarr/0",
            ServerKind::Sonarr,
            false
        ));
        assert!(!server_applies(
            &list,
            "radarr/1",
            ServerKind::Radarr,
            false
        ));
        // An id Seerr lacks is the administrator's to fix, so it's refused later.
        assert!(server_applies(&list, "radarr/7", ServerKind::Radarr, false));
    }

    #[test]
    fn overrides_resolve_against_the_server() {
        let details = server_details(&parse(RADARR_DETAILS));
        assert_eq!(details.profiles.len(), 2);
        assert_eq!(
            details.root_folders[0].detail.as_deref(),
            Some("1.5 TB free")
        );
        let o = overrides(
            &details,
            Some("HD-1080p"),
            Some("/movies/"),
            &["kids".into()],
        )
        .expect("resolves");
        assert_eq!(
            o,
            Overrides {
                profile_id: Some(4),
                root_folder: Some("/movies".into()),
                tags: Some(vec![7]),
            }
        );
        assert_eq!(
            overrides(&details, None, None, &[]),
            Ok(Overrides::default())
        );
        assert!(overrides(&details, Some("8K"), None, &[]).is_err());
        assert!(overrides(&details, None, Some("/nope"), &[]).is_err());
    }

    #[test]
    fn users_map_by_email_then_unique_username() {
        let page = parse(USERS);
        assert_eq!(user_by_email(&page, "ALICE@example.com"), Some(2));
        assert_eq!(user_by_email(&page, "nobody@example.com"), None);
        assert_eq!(user_by_username(&page, "bob"), Some(3));
        // Carol's Plex name.
        assert_eq!(user_by_username(&page, "carolp"), Some(4));
        // Two users answer to "sam".
        assert_eq!(user_by_username(&page, "Sam"), None);
        assert_eq!(user_by_username(&page, ""), None);
        let requester = Requester {
            username: "dave".into(),
            email: Some("dave@example.com".into()),
        };
        assert_eq!(
            new_user(&requester, "pw"),
            Some(
                json!({"email": "dave@example.com", "username": "dave", "password": "pw", "permissions": 32})
            )
        );
        assert_eq!(
            new_user(
                &Requester {
                    username: "eve".into(),
                    email: None
                },
                "pw"
            ),
            None
        );
    }

    #[test]
    fn request_bodies() {
        let plan = RequestPlan {
            media: MediaType::Tv,
            tmdb_id: 1399,
            tvdb_id: Some(121361),
            seasons: vec![],
            is_4k: false,
            server: Some(0),
            overrides: Overrides::default(),
            user_id: Some(3),
        };
        assert_eq!(
            request_body(&plan),
            json!({"mediaType": "tv", "mediaId": 1399, "is4k": false, "seasons": "all",
                   "tvdbId": 121361, "serverId": 0, "userId": 3})
        );
        let movie = RequestPlan {
            media: MediaType::Movie,
            tmdb_id: 603,
            tvdb_id: None,
            seasons: vec![],
            is_4k: true,
            server: None,
            overrides: Overrides {
                profile_id: Some(4),
                root_folder: Some("/movies".into()),
                tags: Some(vec![7]),
            },
            user_id: None,
        };
        assert_eq!(
            request_body(&movie),
            json!({"mediaType": "movie", "mediaId": 603, "is4k": true, "profileId": 4,
                   "rootFolder": "/movies", "tags": [7]})
        );
        let seasons = RequestPlan {
            seasons: vec![1, 2],
            ..plan
        };
        assert_eq!(request_body(&seasons)["seasons"], json!([1, 2]));
    }

    #[test]
    fn edits_name_every_season_and_keep_the_quality() {
        let plan = RequestPlan {
            media: MediaType::Tv,
            tmdb_id: 1399,
            tvdb_id: Some(121361),
            seasons: vec![],
            is_4k: false,
            server: Some(0),
            overrides: Overrides {
                profile_id: Some(4),
                root_folder: None,
                tags: None,
            },
            user_id: Some(3),
        };
        let details = json!({ "seasons": [
            { "seasonNumber": 0 }, { "seasonNumber": 2 }, { "seasonNumber": 1 }
        ] });
        let every = numbered_seasons(&details);
        assert_eq!(every, vec![1, 2]);
        assert_eq!(
            edit_body(&plan, &every),
            json!({"mediaType": "tv", "seasons": [1, 2], "serverId": 0, "profileId": 4})
        );
        let some = RequestPlan {
            seasons: vec![3],
            ..plan
        };
        assert_eq!(edit_body(&some, &every)["seasons"], json!([3]));
        let reference = request_ref(10, MediaType::Tv, 1399, false);
        assert!(edits_in_place(&reference, false));
        assert!(!edits_in_place(&reference, true));
        assert!(!edits_in_place(
            &media_ref(MediaType::Tv, 1399, false),
            false
        ));
    }

    #[test]
    fn post_answers() {
        assert_eq!(
            posted(201, br#"{"id": 42, "status": 2}"#),
            Posted::Created(42)
        );
        assert_eq!(
            posted(202, br#"{"message": "No seasons available to request"}"#),
            Posted::NothingToRequest("No seasons available to request".into())
        );
        assert_eq!(
            posted(
                409,
                br#"{"message": "Request for this media already exists."}"#
            ),
            Posted::Duplicate("Request for this media already exists.".into())
        );
        assert_eq!(
            posted(
                403,
                br#"{"message": "You do not have permission to make 4K movie requests."}"#
            ),
            Posted::Refused("You do not have permission to make 4K movie requests.".into())
        );
        assert!(matches!(
            posted(500, b""),
            Posted::Failed(Error::Unavailable(_))
        ));
        assert!(matches!(
            posted(201, b""),
            Posted::Failed(Error::Internal(_))
        ));
    }

    #[test]
    fn duplicates_resolve_to_the_open_request() {
        let info = parse(TV_DETAILS)["mediaInfo"].clone();
        // Season 2 is on request 11 (approved) and 12 (declined).
        assert_eq!(existing_request(&info, false, &[2], None), Some(11));
        // The requester's own wins over a newer one.
        assert_eq!(existing_request(&info, false, &[], Some(3)), Some(10));
        assert_eq!(existing_request(&info, false, &[], None), Some(13));
        assert_eq!(existing_request(&info, true, &[], None), None);
        assert_eq!(existing_request(&info, false, &[5], None), None);
    }

    #[test]
    fn request_status_reads_the_media() {
        let request = parse(REQUEST_TV);
        let status = request_state("http://seerr", &request, &[]).expect("status");
        assert_eq!(status.upstream_ref, "request/11;type=tv;tmdb=1399;4k=0");
        assert_eq!(status.upstream_url.as_deref(), Some("http://seerr/tv/1399"));
        // Season 2 is processing with a pack and an episode downloading.
        assert_eq!(status.state, State::Downloading);
        assert_eq!(status.downloads.len(), 2, "{:?}", status.downloads);
        assert_eq!(status.downloads[0].season, Some(2));
        assert_eq!(status.downloads[0].episode, None);
        let progress = status.progress.expect("sizes known");
        assert!((progress - 0.5).abs() < 1e-6, "{progress}");
        assert_eq!(status.complete_seasons, vec![1]);
        // Scoped to season 1, it's there.
        let season_1 = request_state("http://seerr", &request, &[1]).expect("status");
        assert_eq!(season_1.state, State::Available);
        let both = request_state("http://seerr", &request, &[1, 2]).expect("status");
        assert_eq!(both.state, State::PartiallyAvailable);
        assert_eq!(both.downloads.len(), 2);
    }

    #[test]
    fn unknown_sizes_report_no_progress() {
        let mut request = parse(REQUEST_TV);
        request["media"]["downloadStatus"][0]["size"] = json!(0);
        let status = request_state("http://seerr", &request, &[2]).expect("status");
        assert_eq!(status.state, State::Downloading);
        assert_eq!(status.progress, None);
    }

    /// The state table: request status × media status.
    #[test]
    fn state_table() {
        let movie = parse(REQUEST_MOVIE);
        let cases: Vec<(i64, i64, bool, State)> = vec![
            (
                request_status::PENDING,
                media_status::PENDING,
                false,
                State::PendingUpstream,
            ),
            (
                request_status::DECLINED,
                media_status::UNKNOWN,
                false,
                State::DeclinedUpstream,
            ),
            (
                request_status::FAILED,
                media_status::PENDING,
                false,
                State::Failed,
            ),
            (
                request_status::APPROVED,
                media_status::PENDING,
                false,
                State::Submitted,
            ),
            (
                request_status::APPROVED,
                media_status::PROCESSING,
                false,
                State::Searching,
            ),
            (
                request_status::APPROVED,
                media_status::PROCESSING,
                true,
                State::Queued,
            ),
            (
                request_status::APPROVED,
                media_status::PARTIALLY_AVAILABLE,
                false,
                State::PartiallyAvailable,
            ),
            (
                request_status::APPROVED,
                media_status::AVAILABLE,
                false,
                State::Available,
            ),
            (
                request_status::COMPLETED,
                media_status::AVAILABLE,
                false,
                State::Available,
            ),
            // Seerr keeps "completed" after the file is deleted: not available.
            (
                request_status::COMPLETED,
                media_status::DELETED,
                false,
                State::Missing,
            ),
            (
                request_status::APPROVED,
                media_status::BLOCKLISTED,
                false,
                State::DeclinedUpstream,
            ),
        ];
        for (index, (request_state_value, media_state_value, downloading, expected)) in
            cases.into_iter().enumerate()
        {
            let mut request = movie.clone();
            request["status"] = json!(request_state_value);
            request["media"]["status"] = json!(media_state_value);
            if !downloading {
                request["media"]["downloadStatus"] = json!([]);
            }
            let status = request_state("http://seerr", &request, &[]).expect("status");
            assert_eq!(status.state, expected, "case {index}");
        }
        // The 4K copy is read from the 4K fields.
        let mut four_k = movie.clone();
        four_k["is4k"] = json!(true);
        four_k["media"]["status4k"] = json!(media_status::AVAILABLE);
        let status = request_state("http://seerr", &four_k, &[]).expect("status");
        assert_eq!(status.state, State::Available);
        assert_eq!(status.upstream_ref, "request/20;type=movie;tmdb=603;4k=1");
    }

    #[test]
    fn titles_without_a_request() {
        let info = parse(TV_DETAILS)["mediaInfo"].clone();
        let reference = media_ref(MediaType::Tv, 1399, false);
        assert_eq!(reference.to_string(), "media/1399;type=tv;4k=0");
        let status = title_state("http://seerr", &reference, Some(&info), &[1]);
        assert_eq!(status.state, State::Available);
        assert_eq!(status.upstream_url.as_deref(), Some("http://seerr/tv/1399"));
        assert_eq!(
            title_state("http://seerr", &reference, None, &[]).state,
            State::Missing
        );
        let inspection = inspect(MediaType::Tv, 1399, Some(&info), false);
        assert!(inspection.managed && inspection.requested && inspection.monitored);
        assert_eq!(
            inspection.upstream_ref.as_deref(),
            Some("request/13;type=tv;tmdb=1399;4k=0")
        );
        assert_eq!(inspection.complete_seasons, vec![1]);
        assert_eq!(inspection.monitored_seasons, vec![1, 2, 3]);
        assert_eq!(
            inspect(MediaType::Tv, 1399, None, false),
            Inspection::default()
        );
    }

    #[test]
    fn requests_mirror_with_their_requesters() {
        let page = parse(REQUESTS_PAGE);
        let (all, more) = page_since(&page, None);
        assert_eq!(all.len(), 2);
        assert!(more);
        let first = &all[0];
        assert_eq!(first.upstream_ref, "request/31;type=tv;tmdb=1399;4k=0");
        assert_eq!(
            first.ids,
            vec![
                (IdKind::Tmdb, "tv/1399".to_string()),
                (IdKind::Tvdb, "series/121361".to_string()),
                (IdKind::Imdb, "tt0944947".to_string()),
            ]
        );
        assert_eq!(first.seasons, vec![3]);
        assert_eq!(first.state, request_status::PENDING);
        let user = first.requester.as_ref().expect("requester");
        assert_eq!(
            (user.id.as_str(), user.username.as_str(), user.name.as_str()),
            ("4", "carolp", "Carol")
        );
        assert_eq!(user.email.as_deref(), Some("carol@example.com"));
        assert_eq!(first.requested_at, "2024-05-02T09:00:00.000Z");
        // Changed before `since`: stop there.
        let since = common::unix_secs("2024-05-02T00:00:00Z");
        let (recent, more) = page_since(&page, since);
        assert_eq!(recent.len(), 1);
        assert!(!more);
    }

    #[test]
    fn key_and_server_warnings() {
        let me = parse(ME);
        assert!(key_warnings(&me, true).is_empty());
        let user = json!({"id": 5, "permissions": permission::REQUEST});
        assert_eq!(key_warnings(&user, true).len(), 2);
        let list = all_servers();
        let defaults = vec![
            (ServerKind::Radarr, false, Some("0".to_string())),
            (ServerKind::Radarr, true, Some("0".to_string())),
            (ServerKind::Sonarr, false, None),
        ];
        let warnings = server_warnings(&list, &defaults);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("isn't a 4K Radarr server"));
    }
}
