// SPDX-License-Identifier: AGPL-3.0-only
//
// The Subsonic API's methods over a `Library`. Every answer is HTTP 200 with
// a `subsonic-response`, failures included, as apps read the error code from
// the body; only `stream`, `download` and `getCoverArt` hand the host media
// or artwork to send.

use crate::{
    library::{LibError, Library},
    model::{
        Album, AlbumOrder, AlbumQuery, Artist, ArtistRef, Folder, ListenerState, PlaylistChange,
        ScanStatus, SearchQuery, Track, musicbrainz_id,
    },
    render::{self, ContentType, Format, Node, Value},
    time::iso8601,
};

/// Articles a name's index letter skips, as Subsonic lists them.
const IGNORED_ARTICLES: &str = "The El La Los Las Le Les";
/// The most items any list returns, as Subsonic caps `size` and `count`.
const MAX_LIST: u32 = 500;

/// Whom a request acts for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub user_id: String,
    pub username: String,
    pub admin: bool,
}

/// Why the host bound a request to no one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFailure {
    Missing,
    Unsupported,
    Conflicting,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub params: Vec<(String, String)>,
    pub auth: Result<Caller, AuthFailure>,
}

/// What the plugin knows beside the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Where an app that tried a password sends its user to make a key.
    pub help_url: String,
    /// Now, in Unix milliseconds.
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Original,
    Opus,
    Aac,
    Flac,
    Mp3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    pub track: String,
    pub format: AudioFormat,
    pub max_bitrate_kbps: Option<u32>,
    /// Where an encode starts, in ms into the track (`timeOffset`).
    pub start_ms: u64,
    pub download: bool,
}

/// The answer, as `api-mount`'s `response`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Body {
        content_type: ContentType,
        content: Vec<u8>,
    },
    Media(Media),
    Artwork {
        work: String,
        size: Option<u32>,
    },
}

/// A Subsonic error: its code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    pub code: u32,
    pub message: String,
    pub help_url: Option<String>,
}

impl Fail {
    fn new(code: u32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            help_url: None,
        }
    }

    fn missing(param: &str) -> Self {
        Self::new(10, format!("Required parameter is missing: {param}"))
    }

    fn invalid(param: &str) -> Self {
        Self::new(0, format!("Invalid value for parameter: {param}"))
    }

    fn node(&self) -> Node {
        Node::new("error")
            .attr("code", self.code)
            .attr("message", self.message.as_str())
            .opt("helpUrl", self.help_url.as_deref())
    }
}

impl From<LibError> for Fail {
    fn from(error: LibError) -> Self {
        match error {
            LibError::NotFound => Fail::new(70, "The requested data was not found"),
            // The host writes these for whoever asked, about what they sent.
            LibError::BadInput(message) => Fail::new(0, message),
            LibError::CapabilityDenied(_) => {
                Fail::new(50, "The user is not authorized for the given operation")
            }
            // Never the host's own words: they may name its internals.
            LibError::Unavailable(_)
            | LibError::RateLimited(_)
            | LibError::Internal(_)
            | LibError::Trapped(_) => Fail::new(0, "The server couldn't answer that right now"),
        }
    }
}

fn auth_fail(failure: AuthFailure, config: &Config) -> Fail {
    match failure {
        AuthFailure::Missing => Fail::missing("apiKey"),
        AuthFailure::Unsupported => Fail {
            code: 42,
            message: "Sign in with an API key (apiKey): this server doesn't take passwords. \
                      Make a music API key in your NoFlex account."
                .into(),
            help_url: Some(config.help_url.clone()),
        },
        AuthFailure::Conflicting => Fail::new(
            43,
            "Multiple conflicting authentication mechanisms provided: send apiKey without u",
        ),
        AuthFailure::Invalid => Fail::new(44, "Invalid API key"),
    }
}

/// What a method answers: a payload inside `subsonic-response`, an empty
/// one, or media for the host to send.
enum Out {
    Payload(Node),
    Empty,
    Reply(Reply),
}

type Answer = Result<Out, Fail>;

/// Repeated query and form fields, in order.
struct Params<'a>(&'a [(String, String)]);

impl<'a> Params<'a> {
    fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn all(&self, key: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn required(&self, key: &str) -> Result<&'a str, Fail> {
        self.get(key)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| Fail::missing(key))
    }

    fn number<T: std::str::FromStr>(&self, key: &str) -> Result<Option<T>, Fail> {
        match self.get(key).filter(|v| !v.is_empty()) {
            None => Ok(None),
            Some(raw) => raw.trim().parse().map(Some).map_err(|_| Fail::invalid(key)),
        }
    }

    /// A list size: `default` when absent, at most [`MAX_LIST`].
    fn size(&self, key: &str, default: u32) -> Result<u32, Fail> {
        Ok(self.number(key)?.unwrap_or(default).min(MAX_LIST))
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some(v) => !matches!(v.trim(), "false" | "0"),
            None => default,
        }
    }

    /// The player's name, as apps send it in `c`.
    fn player(&self) -> &'a str {
        self.get("c")
            .filter(|c| !c.is_empty())
            .unwrap_or("Subsonic")
    }
}

/// Answer one request.
pub async fn handle<L: Library>(library: &L, request: &Request, config: &Config) -> Reply {
    let params = Params(&request.params);
    let format = match params.get("f") {
        Some("json") => Format::Json,
        Some("jsonp") => match params
            .get("callback")
            .filter(|cb| render::valid_callback(cb))
        {
            Some(callback) => Format::Jsonp(callback.to_owned()),
            None => return body(&Format::Json, Err(Fail::missing("callback"))),
        },
        _ => Format::Xml,
    };
    let method = request.path.trim_start_matches('/');
    let method = method.strip_suffix(".view").unwrap_or(method);
    // OpenSubsonic lets an app ask what a server speaks before it has a key,
    // and the answer names nothing of anyone's.
    if method == "getOpenSubsonicExtensions" {
        return extensions(&format);
    }
    let caller = match &request.auth {
        Ok(caller) => caller,
        Err(failure) => return body(&format, Err(auth_fail(*failure, config))),
    };
    match dispatch(library, method, &params, caller, config).await {
        Ok(Out::Reply(reply)) => reply,
        Ok(Out::Payload(node)) => body(&format, Ok(Some(node))),
        Ok(Out::Empty) => body(&format, Ok(None)),
        Err(fail) => body(&format, Err(fail)),
    }
}

fn body(format: &Format, answer: Result<Option<Node>, Fail>) -> Reply {
    let root = match answer {
        Ok(payload) => render::envelope(true, payload),
        Err(fail) => render::envelope(false, Some(fail.node())),
    };
    let (content_type, content) = render::write(format, &root);
    Reply::Body {
        content_type,
        content,
    }
}

/// `getOpenSubsonicExtensions`: the payload is the list itself,
/// `"openSubsonicExtensions": [...]` in JSON, repeated elements in XML.
fn extensions(format: &Format) -> Reply {
    let extension = |name: &str| {
        Node::new("openSubsonicExtensions")
            .attr("name", name)
            .values("versions", vec![Value::Int(1)])
    };
    let root = render::envelope(true, None).list(
        "openSubsonicExtensions",
        vec![
            extension("apiKeyAuthentication"),
            extension("formPost"),
            extension("songLyrics"),
            extension("transcodeOffset"),
        ],
    );
    let (content_type, content) = render::write(format, &root);
    Reply::Body {
        content_type,
        content,
    }
}

async fn dispatch<L: Library>(
    library: &L,
    method: &str,
    params: &Params<'_>,
    caller: &Caller,
    config: &Config,
) -> Answer {
    match method {
        "ping" => Ok(Out::Empty),
        "getLicense" => Ok(Out::Payload(Node::new("license").attr("valid", true))),
        "tokenInfo" => Ok(Out::Payload(
            Node::new("tokenInfo").attr("username", caller.username.as_str()),
        )),
        "getMusicFolders" => music_folders(library).await,
        "getUser" => {
            // A listener may ask after themselves alone; an administrator
            // may name anyone, but users aren't listed, so only themselves.
            let asked = params.get("username").unwrap_or(caller.username.as_str());
            if asked != caller.username {
                return Err(Fail::new(
                    if caller.admin { 70 } else { 50 },
                    if caller.admin {
                        "User not found"
                    } else {
                        "Users may only ask about themselves"
                    },
                ));
            }
            Ok(Out::Payload(user(library, caller).await?))
        }
        "getScanStatus" => Ok(Out::Payload(scan_status(library.scan_status().await?))),
        "startScan" => {
            if !caller.admin {
                return Err(Fail::new(50, "Only an administrator may scan"));
            }
            Ok(Out::Payload(scan_status(library.start_scan().await?)))
        }
        // NoFlex keeps no bookmarks, shares, podcasts or radio stations
        // (yet): each is answered as an empty list, which apps show as such.
        "getBookmarks" => Ok(Out::Payload(
            Node::new("bookmarks").list("bookmark", vec![]),
        )),
        "getShares" => Ok(Out::Payload(Node::new("shares").list("share", vec![]))),
        "getPodcasts" => Ok(Out::Payload(Node::new("podcasts").list("channel", vec![]))),
        "getNewestPodcasts" => Ok(Out::Payload(
            Node::new("newestPodcasts").list("episode", vec![]),
        )),
        "getInternetRadioStations" => Ok(Out::Payload(
            Node::new("internetRadioStations").list("internetRadioStation", vec![]),
        )),
        "getAvatar" => Err(Fail::new(70, "Avatar not found")),
        "getIndexes" => indexes(library, params, false).await,
        "getArtists" => indexes(library, params, true).await,
        "getMusicDirectory" => music_directory(library, params).await,
        "getArtist" => {
            let detail = library.get_artist(params.required("id")?).await?;
            Ok(Out::Payload(
                artist_id3(&detail.artist).list(
                    "album",
                    detail
                        .albums
                        .iter()
                        .map(|a| album_id3(a, "album"))
                        .collect(),
                ),
            ))
        }
        "getAlbum" => {
            let detail = library.get_album(params.required("id")?).await?;
            Ok(Out::Payload(album_id3(&detail.album, "album").list(
                "song",
                detail.tracks.iter().map(|t| child(t, "song")).collect(),
            )))
        }
        "getSong" => {
            let track = library.get_track(params.required("id")?).await?;
            Ok(Out::Payload(child(&track, "song")))
        }
        "getGenres" => {
            let genres = library.genres().await?;
            Ok(Out::Payload(
                Node::new("genres").list(
                    "genre",
                    genres
                        .iter()
                        .map(|g| {
                            Node::new("genre")
                                .attr("songCount", g.track_count)
                                .attr("albumCount", g.album_count)
                                .text(g.name.as_str())
                        })
                        .collect(),
                ),
            ))
        }
        "getAlbumList" => album_list(library, params, false).await,
        "getAlbumList2" => album_list(library, params, true).await,
        "getRandomSongs" => {
            let size = params.size("size", 10)?;
            let folder = folder(library, params).await?;
            let tracks = library
                .random_tracks(
                    size,
                    params.get("genre").map(str::to_owned),
                    params.number("fromYear")?,
                    params.number("toYear")?,
                    folder,
                )
                .await?;
            Ok(songs("randomSongs", &tracks))
        }
        "getSongsByGenre" => {
            let genre = params.required("genre")?.to_owned();
            let count = params.size("count", 10)?;
            let offset = params.number("offset")?.unwrap_or(0);
            let folder = folder(library, params).await?;
            let tracks = library
                .tracks_by_genre(genre, count, offset, folder)
                .await?;
            Ok(songs("songsByGenre", &tracks))
        }
        "getNowPlaying" => {
            let playing = library.playing_now().await?;
            Ok(Out::Payload(
                Node::new("nowPlaying").list(
                    "entry",
                    playing
                        .iter()
                        .map(|p| {
                            child(&p.track, "entry")
                                .attr("username", p.username.as_str())
                                .attr("minutesAgo", (config.now_ms - p.started_at).max(0) / 60_000)
                                .attr("playerId", 0)
                                .attr("playerName", p.player.as_str())
                        })
                        .collect(),
                ),
            ))
        }
        "getStarred" | "getStarred2" => {
            let id3 = method == "getStarred2";
            let folder = folder(library, params).await?;
            let starred = library.get_starred(folder).await?;
            Ok(Out::Payload(
                Node::new(if id3 { "starred2" } else { "starred" })
                    .list("artist", artists(&starred.artists, id3))
                    .list("album", albums(&starred.albums, id3))
                    .list(
                        "song",
                        starred.tracks.iter().map(|t| child(t, "song")).collect(),
                    ),
            ))
        }
        "search2" | "search3" => search(library, params, method == "search3").await,
        "star" | "unstar" => {
            let mut ids = params.all("id");
            ids.extend(params.all("albumId"));
            ids.extend(params.all("artistId"));
            ids.retain(|id| !id.is_empty());
            if ids.is_empty() {
                return Err(Fail::missing("id"));
            }
            library.star(ids, method == "star").await?;
            Ok(Out::Empty)
        }
        "setRating" => {
            let id = params.required("id")?;
            let rating: u8 = params
                .number("rating")?
                .ok_or_else(|| Fail::missing("rating"))?;
            if rating > 5 {
                return Err(Fail::invalid("rating"));
            }
            library.set_rating(id, rating).await?;
            Ok(Out::Empty)
        }
        "scrobble" => {
            let ids = params.all("id");
            if ids.iter().all(String::is_empty) {
                return Err(Fail::missing("id"));
            }
            let times = params
                .all("time")
                .iter()
                .map(|t| t.trim().parse::<i64>().map_err(|_| Fail::invalid("time")))
                .collect::<Result<Vec<_>, _>>()?;
            let submission = params.flag("submission", true);
            for (index, id) in ids.iter().enumerate().filter(|(_, id)| !id.is_empty()) {
                library
                    .scrobble(id, times.get(index).copied(), submission, params.player())
                    .await?;
            }
            Ok(Out::Empty)
        }
        "getPlaylists" => {
            let playlists = library.playlists().await?;
            Ok(Out::Payload(Node::new("playlists").list(
                "playlist",
                playlists.iter().map(playlist).collect(),
            )))
        }
        "getPlaylist" => {
            let detail = library.get_playlist(params.required("id")?).await?;
            Ok(playlist_detail(&detail))
        }
        "createPlaylist" => {
            let tracks = params.all("songId");
            let detail = match params.get("playlistId").filter(|id| !id.is_empty()) {
                Some(id) => {
                    let change = PlaylistChange {
                        name: params.get("name").map(str::to_owned),
                        replace: Some(tracks),
                        ..PlaylistChange::default()
                    };
                    library.update_playlist(id, change).await?;
                    library.get_playlist(id).await?
                }
                None => {
                    let name = params.required("name")?.to_owned();
                    library.create_playlist(name, tracks).await?
                }
            };
            Ok(playlist_detail(&detail))
        }
        "updatePlaylist" => {
            let id = params.required("playlistId")?;
            let remove_indexes = params
                .all("songIndexToRemove")
                .iter()
                .map(|i| {
                    i.trim()
                        .parse::<u32>()
                        .map_err(|_| Fail::invalid("songIndexToRemove"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let change = PlaylistChange {
                name: params.get("name").map(str::to_owned),
                comment: params.get("comment").map(str::to_owned),
                remove_indexes,
                add: params.all("songIdToAdd"),
                replace: None,
            };
            library.update_playlist(id, change).await?;
            Ok(Out::Empty)
        }
        "deletePlaylist" => {
            library.delete_playlist(params.required("id")?).await?;
            Ok(Out::Empty)
        }
        "getPlayQueue" => {
            let Some(queue) = library.play_queue().await? else {
                return Ok(Out::Empty);
            };
            Ok(Out::Payload(
                Node::new("playQueue")
                    .opt("current", queue.current.as_deref())
                    .attr("position", queue.position_ms)
                    .attr("username", caller.username.as_str())
                    .attr("changed", iso8601(queue.changed_at))
                    .attr("changedBy", queue.changed_by.as_str())
                    .list(
                        "entry",
                        queue.tracks.iter().map(|t| child(t, "entry")).collect(),
                    ),
            ))
        }
        "savePlayQueue" => {
            let tracks: Vec<String> = params
                .all("id")
                .into_iter()
                .filter(|id| !id.is_empty())
                .collect();
            let current = params
                .get("current")
                .filter(|c| !c.is_empty())
                .map(str::to_owned);
            let position = params.number("position")?.unwrap_or(0);
            library
                .save_play_queue(tracks, current, position, params.player())
                .await?;
            Ok(Out::Empty)
        }
        "getSimilarSongs" | "getSimilarSongs2" => {
            let count = params.size("count", 50)?;
            let tracks = library
                .similar_tracks(params.required("id")?, count)
                .await?;
            let name = if method == "getSimilarSongs2" {
                "similarSongs2"
            } else {
                "similarSongs"
            };
            Ok(songs(name, &tracks))
        }
        "getTopSongs" => {
            let count = params.size("count", 50)?;
            let tracks = library
                .top_tracks(params.required("artist")?, count)
                .await?;
            Ok(songs("topSongs", &tracks))
        }
        "getArtistInfo" | "getArtistInfo2" => {
            let id3 = method == "getArtistInfo2";
            let count = params.number("count")?.unwrap_or(20).min(100);
            let info = library
                .get_artist_info(params.required("id")?, count)
                .await?;
            let mut node = Node::new(if id3 { "artistInfo2" } else { "artistInfo" })
                .text_child("biography", info.biography)
                .text_child(
                    "musicBrainzId",
                    musicbrainz_id(&info.external_ids, &["musicbrainz-artist"]),
                );
            node = node.list("similarArtist", {
                artists(&info.similar, id3)
                    .into_iter()
                    .map(|n| rename(n, "similarArtist"))
                    .collect()
            });
            Ok(Out::Payload(node))
        }
        "getAlbumInfo" | "getAlbumInfo2" => {
            let info = library.get_album_info(params.required("id")?).await?;
            Ok(Out::Payload(
                Node::new("albumInfo")
                    .text_child("notes", info.notes)
                    .text_child(
                        "musicBrainzId",
                        musicbrainz_id(
                            &info.external_ids,
                            &["musicbrainz-release", "musicbrainz-release-group"],
                        ),
                    ),
            ))
        }
        "getLyrics" => lyrics_by_name(library, params).await,
        "getLyricsBySongId" => {
            let id = params.required("id")?;
            let track = library.get_track(id).await?;
            let Some(lyrics) = library.get_lyrics(id).await? else {
                return Ok(Out::Payload(
                    Node::new("lyricsList").list("structuredLyrics", vec![]),
                ));
            };
            let lines = lyrics
                .lines
                .iter()
                .map(|line| {
                    Node::new("line")
                        .opt("start", line.start_ms.filter(|_| lyrics.synced))
                        .text(line.text.as_str())
                })
                .collect();
            Ok(Out::Payload(Node::new("lyricsList").list(
                "structuredLyrics",
                vec![
                    Node::new("structuredLyrics")
                        .attr("displayArtist", track.artist.as_str())
                        .attr("displayTitle", track.title.as_str())
                        .attr("lang", "xxx")
                        .attr("offset", 0)
                        .attr("synced", lyrics.synced)
                        .list("line", lines),
                ],
            )))
        }
        "stream" => {
            let id = params.required("id")?;
            let track = library.get_track(id).await?;
            let max_bitrate = params.number::<u32>("maxBitRate")?.filter(|max| *max > 0);
            let offset = params.number::<f64>("timeOffset")?.unwrap_or(0.0);
            if !offset.is_finite() || offset < 0.0 {
                return Err(Fail::invalid("timeOffset"));
            }
            let mut media = stream_media(&track, params.get("format"), max_bitrate);
            // `transcodeOffset`: an encode starts there; the file as stored
            // is sent whole, as a player seeks in it by bytes.
            if media.format != AudioFormat::Original {
                media.start_ms = (offset * 1000.0) as u64;
            }
            Ok(Out::Reply(Reply::Media(media)))
        }
        "download" => {
            let id = params.required("id")?;
            library.get_track(id).await?;
            Ok(Out::Reply(Reply::Media(Media {
                track: id.to_owned(),
                format: AudioFormat::Original,
                max_bitrate_kbps: None,
                start_ms: 0,
                download: true,
            })))
        }
        "getCoverArt" => Ok(Out::Reply(Reply::Artwork {
            work: params.required("id")?.to_owned(),
            size: params.number("size")?.filter(|size: &u32| *size > 0),
        })),
        // Navidrome answers an unknown method with HTTP 404; the error in a
        // 200 keeps every answer readable the same way.
        _ => Err(Fail::new(0, format!("Unknown method: {method}"))),
    }
}

/// How `stream` sends `track` for `format` and `maxBitRate`.
pub fn stream_media(track: &Track, format: Option<&str>, max_bitrate: Option<u32>) -> Media {
    let lossy = |format| Media {
        track: track.id.clone(),
        format,
        max_bitrate_kbps: max_bitrate,
        start_ms: 0,
        download: false,
    };
    match format.map(str::to_ascii_lowercase).as_deref() {
        Some("raw") => Media {
            max_bitrate_kbps: None,
            ..lossy(AudioFormat::Original)
        },
        Some("opus" | "ogg") => lossy(AudioFormat::Opus),
        Some("aac" | "m4a") => lossy(AudioFormat::Aac),
        Some("mp3") => lossy(AudioFormat::Mp3),
        Some("flac") => Media {
            max_bitrate_kbps: None,
            ..lossy(AudioFormat::Flac)
        },
        _ => {
            let over = match (
                max_bitrate,
                track.file.as_ref().and_then(|f| f.bitrate_kbps),
            ) {
                (Some(max), Some(bitrate)) => bitrate > max,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if over {
                lossy(AudioFormat::Aac)
            } else {
                Media {
                    max_bitrate_kbps: None,
                    ..lossy(AudioFormat::Original)
                }
            }
        }
    }
}

/// The folder `musicFolderId` names: a position in `getMusicFolders` as it
/// numbers them (Subsonic's ids are integers), or a folder's own id.
async fn folder<L: Library>(library: &L, params: &Params<'_>) -> Result<Option<String>, Fail> {
    let Some(raw) = params.get("musicFolderId").filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    match raw.trim().parse::<usize>() {
        Ok(position) => {
            let folders = library.folders().await?;
            position
                .checked_sub(1)
                .and_then(|index| folders.get(index))
                .map(|folder| Some(folder.id.clone()))
                .ok_or_else(|| Fail::new(70, "Music folder not found"))
        }
        Err(_) => Ok(Some(raw.to_owned())),
    }
}

async fn music_folders<L: Library>(library: &L) -> Answer {
    let folders: Vec<Folder> = library.folders().await?;
    Ok(Out::Payload(
        Node::new("musicFolders").list(
            "musicFolder",
            folders
                .iter()
                .enumerate()
                .map(|(index, folder)| {
                    Node::new("musicFolder")
                        .attr("id", index as u32 + 1)
                        .attr("name", folder.name.as_str())
                })
                .collect(),
        ),
    ))
}

/// `getUser`: the caller, with what NoFlex lets them do through the API.
async fn user<L: Library>(library: &L, caller: &Caller) -> Result<Node, Fail> {
    let folders = library.folders().await?;
    Ok(Node::new("user")
        .attr("username", caller.username.as_str())
        .attr("scrobblingEnabled", true)
        .attr("adminRole", caller.admin)
        .attr("settingsRole", false)
        .attr("downloadRole", true)
        .attr("uploadRole", false)
        .attr("playlistRole", true)
        .attr("coverArtRole", false)
        .attr("commentRole", false)
        .attr("podcastRole", false)
        .attr("streamRole", true)
        .attr("jukeboxRole", false)
        .attr("shareRole", false)
        .attr("videoConversionRole", false)
        .values(
            "folder",
            (1..=folders.len() as u32).map(Value::from).collect(),
        ))
}

/// `getScanStatus` and `startScan`'s answer.
fn scan_status(status: ScanStatus) -> Node {
    Node::new("scanStatus")
        .attr("scanning", status.scanning)
        .attr("count", status.tracks)
}

/// The letter an artist is indexed under.
fn index_letter(artist: &Artist) -> String {
    let name = if artist.sort_name.is_empty() {
        &artist.name
    } else {
        &artist.sort_name
    };
    match name.chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => "#".into(),
    }
}

async fn indexes<L: Library>(library: &L, params: &Params<'_>, id3: bool) -> Answer {
    let folder = folder(library, params).await?;
    // When anything in the folders asked about last changed: apps resync
    // their artists only when it moves on.
    let last_modified = library
        .folders()
        .await?
        .iter()
        .filter(|f| folder.as_ref().is_none_or(|id| *id == f.id))
        .filter_map(|f| f.changed_at)
        .max()
        .unwrap_or(0);
    let mut artists = library.artists(folder).await?;
    artists.sort_by_cached_key(|a| a.sort_name.to_lowercase());
    let mut index: Vec<(String, Vec<Node>)> = Vec::new();
    for artist in &artists {
        let letter = index_letter(artist);
        let node = if id3 {
            artist_id3(artist)
        } else {
            artist_dir(artist)
        };
        match index.iter_mut().find(|(l, _)| *l == letter) {
            Some((_, nodes)) => nodes.push(node),
            None => index.push((letter, vec![node])),
        }
    }
    // `#` goes last, as Subsonic sorts its index.
    index.sort_by(|(a, _), (b, _)| (a == "#").cmp(&(b == "#")).then(a.cmp(b)));
    let index = index
        .into_iter()
        .map(|(letter, nodes)| {
            Node::new("index")
                .attr("name", letter)
                .list("artist", nodes)
        })
        .collect();
    let node = if id3 {
        Node::new("artists")
            .attr("ignoredArticles", IGNORED_ARTICLES)
            .attr("lastModified", last_modified)
            .list("index", index)
    } else {
        Node::new("indexes")
            .attr("lastModified", last_modified)
            .attr("ignoredArticles", IGNORED_ARTICLES)
            .list("shortcut", vec![])
            .list("index", index)
            .list("child", vec![])
    };
    Ok(Out::Payload(node))
}

async fn music_directory<L: Library>(library: &L, params: &Params<'_>) -> Answer {
    let id = params.required("id")?;
    match library.get_artist(id).await {
        Ok(detail) => {
            let artist = &detail.artist;
            return Ok(Out::Payload(
                with_state(
                    Node::new("directory")
                        .attr("id", artist.id.as_str())
                        .attr("name", artist.name.as_str()),
                    &artist.state,
                )
                .list(
                    "child",
                    detail
                        .albums
                        .iter()
                        .map(|a| album_dir(a, "child"))
                        .collect(),
                ),
            ));
        }
        Err(LibError::NotFound) => {}
        Err(error) => return Err(error.into()),
    }
    let detail = library.get_album(id).await?;
    let album = &detail.album;
    Ok(Out::Payload(
        with_state(
            Node::new("directory")
                .attr("id", album.id.as_str())
                .opt("parent", album.artist_id.as_deref())
                .attr("name", album.title.as_str()),
            &album.state,
        )
        .list(
            "child",
            detail.tracks.iter().map(|t| child(t, "child")).collect(),
        ),
    ))
}

fn album_order(name: &str) -> Option<AlbumOrder> {
    Some(match name {
        "random" => AlbumOrder::Random,
        "newest" => AlbumOrder::Newest,
        "highest" => AlbumOrder::Highest,
        "frequent" => AlbumOrder::Frequent,
        "recent" => AlbumOrder::Recent,
        "alphabeticalByName" => AlbumOrder::ByName,
        "alphabeticalByArtist" => AlbumOrder::ByArtist,
        "starred" => AlbumOrder::Starred,
        "byYear" => AlbumOrder::ByYear,
        "byGenre" => AlbumOrder::ByGenre,
        _ => return None,
    })
}

async fn album_list<L: Library>(library: &L, params: &Params<'_>, id3: bool) -> Answer {
    let order = album_order(params.required("type")?).ok_or_else(|| Fail::invalid("type"))?;
    let mut query = AlbumQuery {
        order,
        size: params.size("size", 10)?,
        offset: params.number("offset")?.unwrap_or(0),
        from_year: None,
        to_year: None,
        genre: None,
        folder: folder(library, params).await?,
    };
    match order {
        AlbumOrder::ByYear => {
            query.from_year = Some(
                params
                    .number("fromYear")?
                    .ok_or_else(|| Fail::missing("fromYear"))?,
            );
            query.to_year = Some(
                params
                    .number("toYear")?
                    .ok_or_else(|| Fail::missing("toYear"))?,
            );
        }
        AlbumOrder::ByGenre => query.genre = Some(params.required("genre")?.to_owned()),
        _ => {}
    }
    let found = library.albums(query).await?;
    Ok(Out::Payload(
        Node::new(if id3 { "albumList2" } else { "albumList" }).list("album", albums(&found, id3)),
    ))
}

/// What a search's `query` asks for: apps send `""` (the two quotes) or a
/// lone `*` to list everything when they sync a whole library.
fn search_text(raw: Option<&str>) -> String {
    let text = raw.unwrap_or_default().trim();
    let text = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    text.trim_end_matches('*').trim().to_owned()
}

async fn search<L: Library>(library: &L, params: &Params<'_>, id3: bool) -> Answer {
    let query = SearchQuery {
        text: search_text(params.get("query")),
        artist_count: params.size("artistCount", 20)?,
        artist_offset: params.number("artistOffset")?.unwrap_or(0),
        album_count: params.size("albumCount", 20)?,
        album_offset: params.number("albumOffset")?.unwrap_or(0),
        track_count: params.size("songCount", 20)?,
        track_offset: params.number("songOffset")?.unwrap_or(0),
        folder: folder(library, params).await?,
    };
    let found = library.search(query).await?;
    Ok(Out::Payload(
        Node::new(if id3 {
            "searchResult3"
        } else {
            "searchResult2"
        })
        .list("artist", artists(&found.artists, id3))
        .list("album", albums(&found.albums, id3))
        .list(
            "song",
            found.tracks.iter().map(|t| child(t, "song")).collect(),
        ),
    ))
}

async fn lyrics_by_name<L: Library>(library: &L, params: &Params<'_>) -> Answer {
    let artist = params
        .get("artist")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let title = params
        .get("title")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let empty = || Ok(Out::Payload(Node::new("lyrics")));
    if title.is_empty() {
        return empty();
    }
    let found = library
        .search(SearchQuery {
            text: title.clone(),
            artist_count: 0,
            artist_offset: 0,
            album_count: 0,
            album_offset: 0,
            track_count: 20,
            track_offset: 0,
            folder: None,
        })
        .await?;
    let Some(track) = found.tracks.iter().find(|t| {
        t.title.to_lowercase() == title
            && (artist.is_empty() || t.artist.to_lowercase().contains(&artist))
    }) else {
        return empty();
    };
    let Some(lyrics) = library.get_lyrics(&track.id).await? else {
        return empty();
    };
    let text = lyrics
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Out::Payload(
        Node::new("lyrics")
            .attr("artist", track.artist.as_str())
            .attr("title", track.title.as_str())
            .text(text),
    ))
}

fn songs(name: &'static str, tracks: &[Track]) -> Out {
    Out::Payload(Node::new(name).list("song", tracks.iter().map(|t| child(t, "song")).collect()))
}

fn rename(mut node: Node, name: &'static str) -> Node {
    node.name = name;
    node
}

fn artists(list: &[Artist], id3: bool) -> Vec<Node> {
    list.iter()
        .map(|a| if id3 { artist_id3(a) } else { artist_dir(a) })
        .collect()
}

fn albums(list: &[Album], id3: bool) -> Vec<Node> {
    list.iter()
        .map(|a| {
            if id3 {
                album_id3(a, "album")
            } else {
                album_dir(a, "album")
            }
        })
        .collect()
}

/// `starred`, `userRating`, `playCount` and `played`, where there are any.
fn with_state(node: Node, state: &ListenerState) -> Node {
    node.opt("starred", state.starred_at.map(iso8601))
        .opt("userRating", state.rating)
        .opt(
            "playCount",
            (state.play_count > 0).then_some(state.play_count),
        )
        .opt("played", state.played_at.map(iso8601))
}

fn ref_nodes(name: &'static str, refs: &[ArtistRef]) -> Vec<Node> {
    refs.iter()
        .map(|r| {
            Node::new(name)
                .attr("id", r.id.as_str())
                .attr("name", r.name.as_str())
        })
        .collect()
}

fn genre_nodes(genres: &[String]) -> Vec<Node> {
    genres
        .iter()
        .map(|g| Node::new("genres").attr("name", g.as_str()))
        .collect()
}

/// An artist as a directory (`getIndexes`, `search2`, `getStarred`).
fn artist_dir(artist: &Artist) -> Node {
    with_state(
        Node::new("artist")
            .attr("id", artist.id.as_str())
            .attr("name", artist.name.as_str()),
        &artist.state,
    )
    .attr("albumCount", artist.album_count)
    .attr("coverArt", artist.id.as_str())
}

/// An artist as ID3 tags group them (`getArtists`, `getArtist`, `search3`).
fn artist_id3(artist: &Artist) -> Node {
    with_state(
        Node::new("artist")
            .attr("id", artist.id.as_str())
            .attr("name", artist.name.as_str())
            .attr("coverArt", artist.id.as_str())
            .attr("albumCount", artist.album_count),
        &artist.state,
    )
    .attr("sortName", artist.sort_name.as_str())
    .opt(
        "musicBrainzId",
        musicbrainz_id(&artist.external_ids, &["musicbrainz-artist"]),
    )
}

/// The release type as MusicBrainz capitalizes it.
fn release_type(kind: &str) -> String {
    match kind {
        "ep" => "EP".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

fn album_artists(album: &Album) -> Vec<Node> {
    album
        .artist_id
        .as_ref()
        .map(|id| {
            vec![
                Node::new("artists")
                    .attr("id", id.as_str())
                    .attr("name", album.artist.as_str()),
            ]
        })
        .unwrap_or_default()
}

/// An album as ID3 tags make it (`getAlbum`, `getAlbumList2`, `search3`).
fn album_id3(album: &Album, name: &'static str) -> Node {
    let node = Node::new(name)
        .attr("id", album.id.as_str())
        .attr("name", album.title.as_str())
        .attr("artist", album.artist.as_str())
        .opt("artistId", album.artist_id.as_deref())
        .attr("coverArt", album.id.as_str())
        .attr("songCount", album.track_count)
        .attr("duration", album.duration_ms / 1000)
        .attr("created", iso8601(album.added_at))
        .opt("year", album.year)
        .opt("genre", album.genres.first().map(String::as_str));
    with_state(node, &album.state)
        .attr("sortName", album.sort_title.as_str())
        .opt(
            "musicBrainzId",
            musicbrainz_id(
                &album.external_ids,
                &["musicbrainz-release", "musicbrainz-release-group"],
            ),
        )
        .attr("isCompilation", album.compilation)
        .attr("displayArtist", album.artist.as_str())
        .list("genres", genre_nodes(&album.genres))
        .list("artists", album_artists(album))
        .values(
            "releaseTypes",
            vec![Value::Str(release_type(&album.release_type))],
        )
        .list(
            "recordLabels",
            album
                .label
                .iter()
                .map(|l| Node::new("recordLabels").attr("name", l.as_str()))
                .collect(),
        )
        .child(match album.original_year {
            Some(year) => Node::new("originalReleaseDate").attr("year", year),
            None => Node::new("originalReleaseDate"),
        })
}

/// An album as a directory (`getAlbumList`, `getMusicDirectory`, `search2`).
fn album_dir(album: &Album, name: &'static str) -> Node {
    let node = Node::new(name)
        .attr("id", album.id.as_str())
        .opt("parent", album.artist_id.as_deref())
        .attr("isDir", true)
        .attr("title", album.title.as_str())
        .attr("name", album.title.as_str())
        .attr("album", album.title.as_str())
        .attr("artist", album.artist.as_str())
        .opt("artistId", album.artist_id.as_deref())
        .opt("year", album.year)
        .opt("genre", album.genres.first().map(String::as_str))
        .attr("coverArt", album.id.as_str())
        .attr("songCount", album.track_count)
        .attr("duration", album.duration_ms / 1000)
        .attr("created", iso8601(album.added_at));
    with_state(node, &album.state)
        .attr("mediaType", "album")
        .attr("isCompilation", album.compilation)
        .list("genres", genre_nodes(&album.genres))
}

/// A path for apps that show one: made up from the tags, never where the
/// file is kept.
fn display_path(track: &Track) -> String {
    let clean = |s: &str| s.replace(['/', '\\'], "_");
    let artist = track
        .album_artist
        .as_ref()
        .map_or(track.artist.as_str(), |a| a.name.as_str());
    let album = track.album.as_deref().unwrap_or("Unknown Album");
    let number = track
        .track_number
        .map(|n| format!("{n:02} - "))
        .unwrap_or_default();
    let suffix = track.file.as_ref().map_or("", |f| f.suffix.as_str());
    format!(
        "{}/{}/{number}{}.{suffix}",
        clean(artist),
        clean(album),
        clean(&track.title)
    )
}

/// A track as a `child`, named `name` (`song`, `child`, `entry`).
pub fn child(track: &Track, name: &'static str) -> Node {
    let file = track.file.as_ref();
    let mut node = Node::new(name)
        .attr("id", track.id.as_str())
        .opt("parent", track.album_id.as_deref())
        .attr("isDir", false)
        .attr("title", track.title.as_str())
        .opt("album", track.album.as_deref())
        .attr("artist", track.artist.as_str())
        .opt("track", track.track_number)
        .opt("year", track.year)
        .opt("genre", track.genres.first().map(String::as_str))
        .attr(
            "coverArt",
            track.album_id.as_deref().unwrap_or(track.id.as_str()),
        );
    if let Some(file) = file {
        node = node
            .attr("size", file.size_bytes)
            .attr("contentType", file.content_type.as_str())
            .attr("suffix", file.suffix.as_str())
            .opt("bitRate", file.bitrate_kbps);
    }
    node = node
        .attr("duration", track.duration_ms / 1000)
        .attr("path", display_path(track))
        .opt("discNumber", track.disc_number)
        .attr("created", iso8601(track.added_at));
    with_state(node, &track.state)
        .opt("albumId", track.album_id.as_deref())
        .opt(
            "artistId",
            track
                .artists
                .first()
                .or(track.album_artist.as_ref())
                .map(|a| a.id.as_str()),
        )
        .attr("type", "music")
        .attr("isVideo", false)
        .attr("mediaType", "song")
        .opt("bpm", track.bpm.map(|bpm| bpm.round() as i64))
        .attr("sortName", track.title.as_str())
        .opt(
            "musicBrainzId",
            musicbrainz_id(&track.external_ids, &["musicbrainz-recording"]),
        )
        .attr("displayArtist", track.artist.as_str())
        .opt(
            "displayAlbumArtist",
            track.album_artist.as_ref().map(|a| a.name.as_str()),
        )
        .opt("displayComposer", track.composer.as_deref())
        .opt("channelCount", file.and_then(|f| f.channels))
        .opt("samplingRate", file.and_then(|f| f.sample_rate))
        .opt("bitDepth", file.and_then(|f| f.bit_depth))
        .values(
            "isrc",
            track.isrc.iter().map(|i| Value::Str(i.clone())).collect(),
        )
        .list("genres", genre_nodes(&track.genres))
        .list("artists", ref_nodes("artists", &track.artists))
        .list(
            "albumArtists",
            ref_nodes("albumArtists", track.album_artist.as_slice()),
        )
        .child(
            Node::new("replayGain")
                .opt("trackGain", track.replay_gain.track_gain_db)
                .opt("trackPeak", track.replay_gain.track_peak)
                .opt("albumGain", track.replay_gain.album_gain_db)
                .opt("albumPeak", track.replay_gain.album_peak),
        )
}

fn playlist(p: &crate::model::Playlist) -> Node {
    Node::new("playlist")
        .attr("id", p.id.as_str())
        .attr("name", p.name.as_str())
        .opt("comment", p.comment.as_deref())
        .attr("owner", p.owner.as_str())
        .attr("public", false)
        .attr("songCount", p.track_count)
        .attr("duration", p.duration_ms / 1000)
        .attr("created", iso8601(p.created_at))
        .attr("changed", iso8601(p.changed_at))
        .attr("readonly", p.smart || p.readonly)
}

fn playlist_detail(detail: &crate::model::PlaylistDetail) -> Out {
    Out::Payload(playlist(&detail.playlist).list(
        "entry",
        detail.tracks.iter().map(|t| child(t, "entry")).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::{
        self, ALBUM, ARTIST, Fake, PLAYLIST, TRACK1, TRACK2, call_as, caller, text,
    };

    fn ok(response: &serde_json::Value) {
        assert_eq!(response["status"], "ok", "{response}");
        assert_eq!(response["openSubsonic"], true);
        assert_eq!(response["type"], "noflex");
    }

    fn error_code(response: &serde_json::Value) -> i64 {
        assert_eq!(response["status"], "failed", "{response}");
        response["error"]["code"].as_i64().unwrap()
    }

    fn writes(library: &Fake) -> Vec<String> {
        library.writes.borrow().clone()
    }

    #[test]
    fn every_auth_failure_is_its_error_in_xml_and_json() {
        let library = Fake::default();
        for (failure, code) in [
            (AuthFailure::Missing, 10),
            (AuthFailure::Unsupported, 42),
            (AuthFailure::Conflicting, 43),
            (AuthFailure::Invalid, 44),
        ] {
            for method in ["ping", "getAlbum.view", "stream"] {
                let body = text(call_as(&library, Err(failure), method, &[("f", "json")]));
                let response: serde_json::Value = serde_json::from_str(&body).unwrap();
                let response = &response["subsonic-response"];
                assert_eq!(error_code(response), code, "{failure:?} {method}");
                assert_eq!(
                    response["error"].get("helpUrl").is_some(),
                    failure == AuthFailure::Unsupported
                );
                let xml = text(call_as(&library, Err(failure), method, &[]));
                assert!(xml.contains("status=\"failed\""), "{xml}");
                assert!(xml.contains(&format!("<error code=\"{code}\"")), "{xml}");
            }
        }
        let xml = text(call_as(
            &library,
            Err(AuthFailure::Unsupported),
            "ping",
            &[],
        ));
        assert!(
            xml.contains("helpUrl=\"https://example.test/keys\""),
            "{xml}"
        );
        assert!(writes(&library).is_empty(), "nothing is read for no one");
    }

    #[test]
    fn extensions_answer_without_a_key_and_name_only_what_is_served() {
        let library = Fake::default();
        let body = text(call_as(
            &library,
            Err(AuthFailure::Missing),
            "getOpenSubsonicExtensions",
            &[("f", "json")],
        ));
        let response: serde_json::Value = serde_json::from_str(&body).unwrap();
        let response = &response["subsonic-response"];
        ok(response);
        assert_eq!(
            response["openSubsonicExtensions"],
            json!([
                {"name": "apiKeyAuthentication", "versions": [1]},
                {"name": "formPost", "versions": [1]},
                {"name": "songLyrics", "versions": [1]},
                {"name": "transcodeOffset", "versions": [1]},
            ])
        );
    }

    #[test]
    fn view_suffix_xml_default_and_jsonp() {
        let library = Fake::default();
        let xml = fixtures::xml(&library, "ping.view", &[]);
        assert!(
            xml.contains("<subsonic-response xmlns=\"http://subsonic.org/restapi\" status=\"ok\"")
        );
        assert!(xml.ends_with("/>"));
        let reply = call_as(
            &library,
            Ok(caller()),
            "ping",
            &[("f", "jsonp"), ("callback", "cb")],
        );
        let Reply::Body {
            content_type,
            content,
        } = reply
        else {
            panic!()
        };
        assert_eq!(content_type, ContentType::Javascript);
        assert!(String::from_utf8(content).unwrap().starts_with("cb({"));
        let missing = text(call_as(&library, Ok(caller()), "ping", &[("f", "jsonp")]));
        assert!(missing.contains("\"code\":10"), "{missing}");
        let unknown = fixtures::json(&library, "getEverything", &[]);
        assert_eq!(error_code(&unknown), 0);
    }

    #[test]
    fn library_errors_map_to_subsonic_codes_without_internal_text() {
        for (error, code) in [
            (LibError::NotFound, 70),
            (LibError::CapabilityDenied("x".into()), 50),
            (LibError::BadInput("a smart playlist".into()), 0),
            (LibError::Internal("SELECT secret".into()), 0),
        ] {
            let library = Fake {
                fail: Some(error),
                ..Fake::default()
            };
            let response = fixtures::json(&library, "getAlbum", &[("id", ALBUM)]);
            assert_eq!(error_code(&response), code);
            assert!(!response.to_string().contains("SELECT"));
        }
        let library = Fake::default();
        assert_eq!(
            error_code(&fixtures::json(&library, "getAlbum", &[("id", "nope")])),
            70
        );
        assert_eq!(error_code(&fixtures::json(&library, "getAlbum", &[])), 10);
    }

    #[test]
    fn license_token_and_folders() {
        let library = Fake::default();
        assert_eq!(
            fixtures::json(&library, "getLicense", &[])["license"]["valid"],
            true
        );
        assert_eq!(
            fixtures::json(&library, "tokenInfo", &[])["tokenInfo"]["username"],
            "listener"
        );
        let folders = fixtures::json(&library, "getMusicFolders", &[]);
        assert_eq!(
            folders["musicFolders"]["musicFolder"],
            json!([{"id": 1, "name": "Music"}])
        );
    }

    #[test]
    fn indexes_group_artists_by_letter_with_numbers_last() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getIndexes", &[("musicFolderId", "1")]);
        let indexes = &response["indexes"];
        assert_eq!(indexes["ignoredArticles"], "The El La Los Las Le Les");
        let names: Vec<_> = indexes["index"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["A", "B", "#"]);
        assert_eq!(indexes["index"][1]["artist"][0]["name"], "The Band");
        let artists = fixtures::json(&library, "getArtists", &[]);
        let band = &artists["artists"]["index"][1]["artist"][0];
        assert_eq!(band["albumCount"], 1);
        assert_eq!(band["coverArt"], ARTIST);
        assert_eq!(band["musicBrainzId"], "mb-artist");
        assert_eq!(band["starred"], "2024-01-02T03:04:05.000Z");
        let unknown = fixtures::json(&library, "getArtists", &[("musicFolderId", "9")]);
        assert_eq!(error_code(&unknown), 70);
    }

    #[test]
    fn music_directory_walks_artist_then_album() {
        let library = Fake::default();
        let artist = fixtures::json(&library, "getMusicDirectory", &[("id", ARTIST)]);
        let dir = &artist["directory"];
        assert_eq!(dir["name"], "The Band");
        assert_eq!(dir["child"][0]["isDir"], true);
        assert_eq!(dir["child"][0]["id"], ALBUM);
        assert_eq!(dir["child"][0]["parent"], ARTIST);
        let album = fixtures::json(&library, "getMusicDirectory", &[("id", ALBUM)]);
        let dir = &album["directory"];
        assert_eq!(dir["parent"], ARTIST);
        assert_eq!(dir["userRating"], 4);
        assert_eq!(dir["child"].as_array().unwrap().len(), 2);
        assert_eq!(dir["child"][0]["isDir"], false);
        let missing = fixtures::json(&library, "getMusicDirectory", &[("id", TRACK1)]);
        assert_eq!(error_code(&missing), 70);
    }

    #[test]
    fn artist_and_album_carry_open_subsonic_fields() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getArtist", &[("id", ARTIST)]);
        assert_eq!(response["artist"]["album"][0]["name"], "First Light");
        let response = fixtures::json(&library, "getAlbum", &[("id", ALBUM)]);
        let album = &response["album"];
        assert_eq!(album["songCount"], 2);
        assert_eq!(album["duration"], 400);
        assert_eq!(album["genre"], "Rock");
        assert_eq!(
            album["genres"],
            json!([{"name": "Rock"}, {"name": "Indie"}])
        );
        assert_eq!(album["releaseTypes"], json!(["EP"]));
        assert_eq!(album["originalReleaseDate"], json!({"year": 2019}));
        assert_eq!(album["recordLabels"], json!([{"name": "Label"}]));
        assert_eq!(
            album["artists"],
            json!([{"id": ARTIST, "name": "The Band"}])
        );
        assert_eq!(album["musicBrainzId"], "mb-release");
        assert_eq!(album["playCount"], 3);
        assert_eq!(album["song"][1]["title"], "Noon");
        let xml = fixtures::xml(&library, "getAlbum", &[("id", ALBUM)]);
        assert!(xml.contains("<releaseTypes>EP</releaseTypes>"), "{xml}");
        assert!(xml.contains("<song id=\"") && xml.contains("</album>"));
    }

    #[test]
    fn song_child_is_complete_and_never_a_real_path() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getSong", &[("id", TRACK1)]);
        let song = &response["song"];
        assert_eq!(song["parent"], ALBUM);
        assert_eq!(song["isDir"], false);
        assert_eq!(song["coverArt"], ALBUM);
        assert_eq!(song["suffix"], "flac");
        assert_eq!(song["contentType"], "audio/flac");
        assert_eq!(song["duration"], 200);
        assert_eq!(song["bitRate"], 900);
        assert_eq!(song["path"], "The Band/First Light/01 - Dawn _ Dusk.flac");
        assert_eq!(song["created"], "2024-01-02T03:04:05.000Z");
        assert_eq!(song["artistId"], ARTIST);
        assert_eq!(song["bpm"], 120);
        assert_eq!(song["musicBrainzId"], "mb-1");
        assert_eq!(song["isrc"], json!(["USABC2000001"]));
        assert_eq!(song["artists"][1], json!({"id": "guest", "name": "Guest"}));
        assert_eq!(
            song["albumArtists"],
            json!([{"id": ARTIST, "name": "The Band"}])
        );
        assert_eq!(song["displayArtist"], "The Band feat. Guest");
        assert_eq!(
            song["replayGain"],
            json!({"trackGain": -6.5, "trackPeak": 0.98})
        );
        assert_eq!(song["samplingRate"], 44_100);
        assert_eq!(song["mediaType"], "song");
        assert!(song.get("playCount").is_none());
    }

    #[test]
    fn genres_carry_counts_and_name_as_value() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getGenres", &[]);
        assert_eq!(
            response["genres"]["genre"],
            json!([{"songCount": 2, "albumCount": 1, "value": "Rock"}])
        );
        let xml = fixtures::xml(&library, "getGenres", &[]);
        assert!(xml.contains("<genre songCount=\"2\" albumCount=\"1\">Rock</genre>"));
    }

    #[test]
    fn album_lists_map_types_and_require_their_parameters() {
        let library = Fake::default();
        let response = fixtures::json(
            &library,
            "getAlbumList2",
            &[
                ("type", "byYear"),
                ("fromYear", "2000"),
                ("toYear", "1990"),
                ("size", "900"),
            ],
        );
        assert_eq!(response["albumList2"]["album"][0]["id"], ALBUM);
        let response = fixtures::json(
            &library,
            "getAlbumList",
            &[("type", "alphabeticalByArtist")],
        );
        assert_eq!(response["albumList"]["album"][0]["isDir"], true);
        assert_eq!(
            writes(&library),
            [
                "albums AlbumQuery { order: ByYear, size: 500, offset: 0, from_year: Some(2000), to_year: Some(1990), genre: None, folder: None }",
                "albums AlbumQuery { order: ByArtist, size: 10, offset: 0, from_year: None, to_year: None, genre: None, folder: None }",
            ]
        );
        for params in [
            &[("type", "byYear"), ("fromYear", "2000")][..],
            &[("type", "byGenre")][..],
            &[][..],
        ] {
            assert_eq!(
                error_code(&fixtures::json(&library, "getAlbumList2", params)),
                10
            );
        }
        assert_eq!(
            error_code(&fixtures::json(
                &library,
                "getAlbumList2",
                &[("type", "best")]
            )),
            0
        );
    }

    #[test]
    fn random_and_genre_songs_pass_their_filters() {
        let library = Fake::default();
        let response = fixtures::json(
            &library,
            "getRandomSongs",
            &[
                ("size", "3"),
                ("genre", "Rock"),
                ("fromYear", "1990"),
                ("musicFolderId", "1"),
            ],
        );
        assert_eq!(response["randomSongs"]["song"].as_array().unwrap().len(), 2);
        let response = fixtures::json(
            &library,
            "getSongsByGenre",
            &[("genre", "Rock"), ("count", "5"), ("offset", "10")],
        );
        assert_eq!(response["songsByGenre"]["song"][0]["id"], TRACK1);
        assert_eq!(
            writes(&library),
            [
                format!(
                    "random 3 Some(\"Rock\") Some(1990) None Some(\"{}\")",
                    fixtures::FOLDER
                ),
                "by-genre Rock 5 10 None".to_owned(),
            ]
        );
        assert_eq!(
            error_code(&fixtures::json(&library, "getSongsByGenre", &[])),
            10
        );
    }

    #[test]
    fn now_playing_says_how_long_ago() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getNowPlaying", &[]);
        let entry = &response["nowPlaying"]["entry"][0];
        assert_eq!(entry["minutesAgo"], 5);
        assert_eq!(entry["username"], "listener");
        assert_eq!(entry["playerName"], "Phone");
        assert_eq!(entry["title"], "Dawn / Dusk");
    }

    #[test]
    fn starred_in_both_shapes() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getStarred", &[]);
        assert_eq!(response["starred"]["album"][0]["isDir"], true);
        assert!(response["starred"]["artist"][0].get("sortName").is_none());
        let response = fixtures::json(&library, "getStarred2", &[]);
        assert_eq!(response["starred2"]["album"][0]["name"], "First Light");
        assert_eq!(response["starred2"]["artist"][0]["sortName"], "band");
        assert_eq!(response["starred2"]["song"][0]["id"], TRACK1);
    }

    #[test]
    fn search_lists_everything_for_an_empty_or_quoted_query() {
        let library = Fake::default();
        for query in ["\"\"", "*", ""] {
            let response = fixtures::json(&library, "search3", &[("query", query)]);
            assert_eq!(
                response["searchResult3"]["song"].as_array().unwrap().len(),
                2
            );
        }
        let response = fixtures::json(&library, "search2", &[("query", "dawn")]);
        assert_eq!(response["searchResult2"]["album"][0]["isDir"], true);
        assert_eq!(
            writes(&library),
            [
                "search \"\"",
                "search \"\"",
                "search \"\"",
                "search \"dawn\""
            ]
        );
    }

    #[test]
    fn star_rate_and_scrobble_send_every_id() {
        let library = Fake::default();
        ok(&fixtures::json(
            &library,
            "star",
            &[
                ("id", TRACK1),
                ("id", TRACK2),
                ("albumId", ALBUM),
                ("artistId", ARTIST),
            ],
        ));
        ok(&fixtures::json(&library, "unstar", &[("albumId", ALBUM)]));
        ok(&fixtures::json(
            &library,
            "setRating",
            &[("id", ALBUM), ("rating", "0")],
        ));
        ok(&fixtures::json(
            &library,
            "scrobble",
            &[
                ("id", TRACK1),
                ("time", "1000"),
                ("id", TRACK2),
                ("c", "Phone"),
            ],
        ));
        ok(&fixtures::json(
            &library,
            "scrobble",
            &[("id", TRACK1), ("submission", "false")],
        ));
        assert_eq!(
            writes(&library),
            [
                format!("star [\"{TRACK1}\", \"{TRACK2}\", \"{ALBUM}\", \"{ARTIST}\"] true"),
                format!("star [\"{ALBUM}\"] false"),
                format!("rate {ALBUM} 0"),
                format!("scrobble {TRACK1} Some(1000) true Phone"),
                format!("scrobble {TRACK2} None true Phone"),
                format!("scrobble {TRACK1} None false Subsonic"),
            ]
        );
        assert_eq!(error_code(&fixtures::json(&library, "star", &[])), 10);
        assert_eq!(
            error_code(&fixtures::json(
                &library,
                "setRating",
                &[("id", ALBUM), ("rating", "6")]
            )),
            0
        );
    }

    #[test]
    fn playlists_list_read_create_replace_update_and_delete() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getPlaylists", &[]);
        let playlist = &response["playlists"]["playlist"][0];
        assert_eq!(playlist["owner"], "listener");
        assert_eq!(playlist["songCount"], 2);
        assert_eq!(playlist["readonly"], false);
        let shared = &response["playlists"]["playlist"][1];
        assert_eq!(shared["owner"], "Ana");
        assert_eq!(shared["readonly"], true, "shared to listen to");
        let response = fixtures::json(&library, "getPlaylist", &[("id", PLAYLIST)]);
        assert_eq!(response["playlist"]["entry"][1]["id"], TRACK2);
        let created = fixtures::json(
            &library,
            "createPlaylist",
            &[("name", "New"), ("songId", TRACK2), ("songId", TRACK1)],
        );
        assert_eq!(created["playlist"]["id"], PLAYLIST);
        ok(&fixtures::json(
            &library,
            "createPlaylist",
            &[("playlistId", PLAYLIST), ("songId", TRACK1)],
        ));
        ok(&fixtures::json(
            &library,
            "updatePlaylist",
            &[
                ("playlistId", PLAYLIST),
                ("name", "Renamed"),
                ("songIdToAdd", TRACK1),
                ("songIndexToRemove", "0"),
                ("songIndexToRemove", "1"),
            ],
        ));
        ok(&fixtures::json(
            &library,
            "deletePlaylist",
            &[("id", PLAYLIST)],
        ));
        assert_eq!(
            writes(&library),
            [
                format!("create New [\"{TRACK2}\", \"{TRACK1}\"]"),
                format!(
                    "update {PLAYLIST} PlaylistChange {{ name: None, comment: None, remove_indexes: [], add: [], replace: Some([\"{TRACK1}\"]) }}"
                ),
                format!(
                    "update {PLAYLIST} PlaylistChange {{ name: Some(\"Renamed\"), comment: None, remove_indexes: [0, 1], add: [\"{TRACK1}\"], replace: None }}"
                ),
                format!("delete {PLAYLIST}"),
            ]
        );
        assert_eq!(
            error_code(&fixtures::json(&library, "createPlaylist", &[])),
            10
        );
    }

    #[test]
    fn play_queue_round_trips() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getPlayQueue", &[]);
        let queue = &response["playQueue"];
        assert_eq!(queue["current"], TRACK2);
        assert_eq!(queue["position"], 12_345);
        assert_eq!(queue["username"], "listener");
        assert_eq!(queue["changedBy"], "Phone");
        assert_eq!(queue["entry"].as_array().unwrap().len(), 2);
        let none = Fake {
            no_queue: true,
            ..Fake::default()
        };
        let response = fixtures::json(&none, "getPlayQueue", &[]);
        ok(&response);
        assert!(response.get("playQueue").is_none());
        ok(&fixtures::json(
            &library,
            "savePlayQueue",
            &[
                ("id", TRACK1),
                ("id", TRACK2),
                ("current", TRACK2),
                ("position", "500"),
                ("c", "Car"),
            ],
        ));
        assert_eq!(
            writes(&library),
            [format!(
                "save-queue [\"{TRACK1}\", \"{TRACK2}\"] Some(\"{TRACK2}\") 500 Car"
            )]
        );
    }

    #[test]
    fn similar_top_and_info() {
        let library = Fake::default();
        let response = fixtures::json(&library, "getSimilarSongs2", &[("id", ARTIST)]);
        assert_eq!(response["similarSongs2"]["song"][0]["id"], TRACK2);
        let response = fixtures::json(
            &library,
            "getTopSongs",
            &[("artist", "The Band"), ("count", "3")],
        );
        assert_eq!(response["topSongs"]["song"].as_array().unwrap().len(), 2);
        let response = fixtures::json(&library, "getArtistInfo2", &[("id", ARTIST)]);
        let info = &response["artistInfo2"];
        assert_eq!(info["biography"], "Formed in a garage.");
        assert_eq!(info["musicBrainzId"], "mb-artist");
        assert_eq!(info["similarArtist"][0]["name"], "ABBA");
        assert_eq!(info["similarArtist"][0]["albumCount"], 1);
        let xml = fixtures::xml(&library, "getArtistInfo", &[("id", ARTIST)]);
        assert!(
            xml.contains("<biography>Formed in a garage.</biography>"),
            "{xml}"
        );
        assert!(xml.contains("<similarArtist id=\"abba\""), "{xml}");
        let response = fixtures::json(&library, "getAlbumInfo2", &[("id", ALBUM)]);
        assert_eq!(response["albumInfo"]["notes"], "Recorded live.");
        assert_eq!(response["albumInfo"]["musicBrainzId"], "mb-release");
        assert_eq!(
            writes(&library),
            [
                format!("similar {ARTIST} 50"),
                "top The Band 3".to_owned(),
                format!("artist-info {ARTIST} 20"),
                format!("artist-info {ARTIST} 20"),
            ]
        );
    }

    #[test]
    fn lyrics_by_name_and_by_song() {
        let library = Fake::default();
        let response = fixtures::json(
            &library,
            "getLyrics",
            &[("artist", "the band"), ("title", "Dawn / Dusk")],
        );
        assert_eq!(response["lyrics"]["value"], "Wake up\nSleep");
        assert_eq!(response["lyrics"]["artist"], "The Band feat. Guest");
        let response = fixtures::json(&library, "getLyrics", &[("title", "Unknown")]);
        assert_eq!(response["lyrics"], json!({}));
        let response = fixtures::json(&library, "getLyricsBySongId", &[("id", TRACK1)]);
        let lyrics = &response["lyricsList"]["structuredLyrics"][0];
        assert_eq!(lyrics["synced"], true);
        assert_eq!(lyrics["lang"], "xxx");
        assert_eq!(lyrics["displayTitle"], "Dawn / Dusk");
        assert_eq!(lyrics["line"][1], json!({"start": 2500, "value": "Sleep"}));
        let response = fixtures::json(&library, "getLyricsBySongId", &[("id", TRACK2)]);
        assert_eq!(response["lyricsList"]["structuredLyrics"], json!([]));
    }

    #[test]
    fn stream_download_and_cover_art_delegate_to_the_host() {
        let library = Fake::default();
        let media = |params: &[(&str, &str)]| {
            let mut all = vec![("id", TRACK1)];
            all.extend_from_slice(params);
            match call_as(&library, Ok(caller()), "stream.view", &all) {
                Reply::Media(media) => (media.format, media.max_bitrate_kbps, media.download),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(media(&[]), (AudioFormat::Original, None, false));
        assert_eq!(
            media(&[("format", "raw"), ("maxBitRate", "128")]),
            (AudioFormat::Original, None, false)
        );
        assert_eq!(
            media(&[("format", "mp3"), ("maxBitRate", "192")]),
            (AudioFormat::Mp3, Some(192), false)
        );
        assert_eq!(media(&[("format", "aac")]), (AudioFormat::Aac, None, false));
        assert_eq!(
            media(&[("format", "opus")]),
            (AudioFormat::Opus, None, false)
        );
        assert_eq!(
            media(&[("format", "flac")]),
            (AudioFormat::Flac, None, false)
        );
        // The file is 900 kb/s: over 320 it's encoded, under 1000 it isn't.
        assert_eq!(
            media(&[("maxBitRate", "320")]),
            (AudioFormat::Aac, Some(320), false)
        );
        assert_eq!(
            media(&[("maxBitRate", "1000")]),
            (AudioFormat::Original, None, false)
        );
        assert_eq!(
            media(&[("maxBitRate", "0")]),
            (AudioFormat::Original, None, false)
        );
        let unknown = text(call_as(
            &library,
            Ok(caller()),
            "stream",
            &[("id", "nope"), ("f", "json")],
        ));
        assert!(unknown.contains("\"code\":70"), "{unknown}");
        assert_eq!(
            call_as(&library, Ok(caller()), "download", &[("id", TRACK2)]),
            Reply::Media(Media {
                track: TRACK2.into(),
                format: AudioFormat::Original,
                max_bitrate_kbps: None,
                start_ms: 0,
                download: true,
            })
        );
        // `transcodeOffset`: an encode starts there; the file as stored
        // is sent whole.
        let offset = |params: &[(&str, &str)]| {
            let mut all = vec![("id", TRACK2)];
            all.extend_from_slice(params);
            match call_as(&library, Ok(caller()), "stream", &all) {
                Reply::Media(media) => media.start_ms,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            offset(&[("format", "opus"), ("timeOffset", "61.5")]),
            61_500
        );
        assert_eq!(offset(&[("format", "raw"), ("timeOffset", "61")]), 0);
        let bad = text(call_as(
            &library,
            Ok(caller()),
            "stream",
            &[("id", TRACK2), ("timeOffset", "-3"), ("f", "json")],
        ));
        assert!(bad.contains("\"code\":0"), "{bad}");
        assert_eq!(
            call_as(
                &library,
                Ok(caller()),
                "getCoverArt",
                &[("id", ALBUM), ("size", "300")]
            ),
            Reply::Artwork {
                work: ALBUM.into(),
                size: Some(300),
            }
        );
    }

    #[test]
    fn a_user_scans_and_empty_lists_answer_apps_that_ask_on_connect() {
        let library = Fake::default();
        let user = fixtures::json(&library, "getUser", &[("username", "listener")]);
        ok(&user);
        assert_eq!(user["user"]["username"], "listener");
        assert_eq!(user["user"]["adminRole"], false);
        assert_eq!(user["user"]["streamRole"], true);
        assert_eq!(user["user"]["folder"], json!([1]));
        let other = fixtures::json(&library, "getUser", &[("username", "someone")]);
        assert_eq!(error_code(&other), 50);

        let scan = fixtures::json(&library, "getScanStatus", &[]);
        assert_eq!(scan["scanStatus"], json!({"scanning": false, "count": 2}));
        let refused = fixtures::json(&library, "startScan", &[]);
        assert_eq!(error_code(&refused), 50);
        assert!(writes(&library).is_empty());
        let admin = Caller {
            admin: true,
            ..caller()
        };
        let started = text(call_as(&library, Ok(admin), "startScan", &[("f", "json")]));
        assert!(started.contains("\"scanning\":true"), "{started}");
        assert_eq!(writes(&library), ["start-scan"]);

        for (method, list) in [
            ("getBookmarks", "bookmarks"),
            ("getShares", "shares"),
            ("getPodcasts", "podcasts"),
            ("getInternetRadioStations", "internetRadioStations"),
        ] {
            let answer = fixtures::json(&library, method, &[]);
            ok(&answer);
            assert!(answer.get(list).is_some(), "{method}: {answer}");
        }
        assert_eq!(error_code(&fixtures::json(&library, "getAvatar", &[])), 70);
    }

    #[test]
    fn indexes_say_when_the_library_last_changed() {
        let library = Fake::default();
        let indexes = fixtures::json(&library, "getIndexes", &[]);
        assert_eq!(indexes["indexes"]["lastModified"], json!(fixtures::T0));
        let artists = fixtures::json(&library, "getArtists", &[]);
        assert_eq!(artists["artists"]["lastModified"], json!(fixtures::T0));
    }
}
