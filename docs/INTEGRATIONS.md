# Requests, problem reports, discovery, skip markers, books and music apps

How an administrator sets up the integrations that reach outside the library: browsing and requesting titles NoFlex doesn't have, handing requests to Sonarr, Radarr or Seerr, working through viewers' reports of problems, timing intros and credits with TheIntroDB, describing ebooks and audiobooks, and letting Subsonic music apps play the music library. Each one is a plugin ([`PLUGINS.md`](PLUGINS.md)); this page is about running them.

## Discovery

Viewers browse films and series outside the library from **Discover**, and search shows them after the library's own results. Every title says whether the library holds it, for that viewer, season by season for a series.

- **Off until you turn it on**, in Administration → Requests → Settings. Browsing sends what viewers look at to the discovery provider, so a server says so before it does.
- The provider is TMDb's plugin (`tmdb`), which already describes the library. With your own TMDb key in its settings, discovery uses it too.
- Who may browse is part of the request policy below (`discover`); turning it off for someone hides Discover from them.
- Posters and photos come through the server, from `/discover/images/…` URLs it signs: clients never reach the provider, and can fetch only images the server offered. Studio, network and streaming service logos come the same way.

### Browsing by genre, studio, network and service

Beside its lists of what's trending, popular and coming soon, Discover has rails of film and series genres, streaming services, studios and networks; each opens a grid of its titles. Every grid has a filter sheet:

| Filter | |
| --- | --- |
| Films or series | |
| Sort | Popularity, rating, release date or title, either way. Sorting by rating leaves out titles with under 100 votes unless you set a minimum. |
| Genres | Titles in any of them, or in all. |
| Released / first aired | A window of dates: a film's first release anywhere, a series' first episode. |
| Rating and votes | At least this rating out of 10, from at least this many votes. |
| Runtime | Shortest and longest, in minutes; a series' episodes. |
| Original language | |
| Streaming on | The services of the discovery region. |
| Studios, networks, keywords | Searched by name; TMDb can't search networks, so its plugin offers a list of well-known ones. |

Studios, networks, keywords and services each match a title carrying any one of those picked. The web keeps a filter in its address, so a grid can be bookmarked or shared.

**Region.** Administration → Requests → Settings has a region beside the Discover switch (the United States until you pick another; the list loads once discovery is on). It decides which streaming services Discover offers and where "Coming soon" and "In cinemas" are counted.

TMDb's plugin keeps list pages an hour and a filter's choices (genres, services, languages) a day; the server keeps pages half an hour and choices six hours, so a household browsing the same grids asks TMDb once.

## Requests

Viewers request films, whole series, seasons or single episodes, in standard quality or 4K where allowed. NoFlex owns every request end to end, whichever service fetches it.

### Who may request what

Administration → Requests → Settings holds the defaults; a user's own page in Administration → Users can override any of them.

| Setting | Default | |
| --- | --- | --- |
| Request films / series | on | |
| Request 4K | off | Only where a 4K connection is set up. |
| Approve automatically (films, series, 4K) | off | Otherwise a request waits for an administrator. |
| Advanced options | off | Lets the requester choose how a service fetches it: the options each service offers, such as its quality profile, folder and server. |
| Quotas | none | Requests per kind over a number of days. Requests someone else made first don't count. |
| Request what they add to their Watchlist | off | Lets them have titles they add to their watchlist requested for them, once they turn it on themselves. |
| Can report problems | on | See [Problem reports](#problem-reports). |

Administrators may request anything, without quotas, and their requests are approved at once. Guests can't request.

### From the Watchlist

Where the policy allows it, a viewer can turn on **Request what I add to my Watchlist** in Account → Requests (off until they do). A title they then add that the library doesn't have and they haven't already asked for is requested for them, exactly as if they'd asked: their policy, quota and approval apply, and it joins the request someone else already made for it. If it can't be requested (their quota is spent, or they may not request that kind), it stays on the watchlist and they get a quiet notification saying why. The request shows "From your Watchlist" in My requests and on the watchlist card. Taking the title off the watchlist withdraws the request only while it's the watchlist's own, still waits for approval, and nobody else has joined it.

### For someone else

An administrator can request a title for another user from the request dialog (**Advanced** → **Request for**). It's that user's request: they're its requester, it's in their My requests, and they're told what happens to it. It's approved as the administrator's own requests are, and doesn't count toward the user's quota. Its history says who made it, and the administrators' list shows it as theirs "for" the user.

### One request per title

Asking for a title someone already requested joins their request: both are told when it arrives, and the second viewer's quota isn't spent. Asking for something the library already plays is refused. When a requester withdraws a request others joined, the next of them takes it over.

### Approval and the queue

Administration → Requests lists every request; **Pending** is the approval queue. Rejecting takes a note the requester sees. Every action, by whom and when, is kept in the request's history.

### Changing a request

An administrator can change any request, in any status: its quality, seasons and future seasons, the service it goes to, and the options that service offers (the profile, folder, tags, server, series type or minimum availability, as each service has them). **Edit** opens the same form **Approve** does, so approving can change anything first. A note goes to its requesters, who are told what they asked for changed ("4K instead of Standard"), never how it's fetched. The history shows each change, before and after. Quotas aren't charged again.

| Status | What a change does |
| --- | --- |
| Pending | Only the request changes; approval still decides. A request made in Seerr is edited there, or, for another quality or service, withdrawn there and kept here to hand over once approved. |
| Approved, not yet sent | It goes as changed. |
| With a service, or failed there | The service changes it at once: the profile, folder (moving its files), tags and monitored seasons in place on the same connection. Seasons taken off are unmonitored; added ones are searched for. Another connection (a 4K change usually means another server, as the routes decide unless you pick one) withdraws it from the old one as cancelling does, deleting nothing, and hands it to the new one. A service that refuses the change leaves the request as it was. |
| Available | Adding seasons or asking for 4K sends it back through acquisition; a 4K request counts only what plays in 4K. Other changes are kept, and the service hears only what it should stop watching for. |
| Rejected or cancelled | It keeps the change and stays closed; **Approve** reopens it. |

A change that makes it the same as another open request (same title and quality, the other covering every season it asks for) closes it instead, and its requesters join the open one, as asking for a title someone already requested does. Seerr's own edit keeps a request's quality and applies to what it sends on afterwards: Radarr and Sonarr keep the profile and folder of what they already have, and seasons taken off stay monitored there.

### Where requests go

Add a connection for each server in Administration → Plugins → Radarr, Sonarr or Seerr (URL and API key, and whether it's the 4K or the anime server); **Test** shows its version, profiles and folders, or why it can't be reached. Several servers of one service are several connections.

Routes in Administration → Requests → Routes decide which connection takes a request, tried in order: by kind, quality, anime, original language, the library it's for and who asked. Each route can set whether the service searches at once and any option its service offers: Radarr's and Sonarr's profile, root folder and tags, Sonarr's series type, Radarr's minimum availability, Seerr's server and that server's profile, folder and tags. A request no route takes goes to a connection that serves its kind and quality and can look up one of its ids, anime connections first for anime. A route or a request's service whose plugin or connection is removed is passed over for the next that fits; a request made in a removed Seerr is approved or rejected in NoFlex alone.

| Service | Takes | Notes |
| --- | --- | --- |
| Radarr | Films | Needs a TMDb or IMDb id. Cancelling unmonitors the film; nothing is deleted. |
| Sonarr | Series, seasons, episodes, specials | Needs a TheTVDB id, or a TMDb or IMDb one Sonarr can look up. Only the requested seasons' monitoring changes. Cancelling unmonitors them; nothing is deleted. |
| Seerr (also Jellyseerr, Overseerr) | Films, series, seasons | Requests arrive approved, in the requester's name where a Seerr user has the same username (optionally created). Requests made in Seerr itself appear in NoFlex's queue, and approving or declining them here decides them there. |

### After approval

The server hands an approved request to its connection, then follows it: searching, queued, downloading (with progress), importing. A service that can't be reached keeps what the request said and is asked again later; one that lost the title fails the request, for an administrator to **Retry**.

**Only the library says a request is available.** When a scan adds what was asked for, the request turns available (or partly available, season by season against what has aired) and its requesters are told; what Sonarr or Radarr says about its own files only ever counts as importing. Seerr's idea of availability, which comes from its media server, isn't used at all. How many episodes have aired is kept with a series request when it's made and brought up to date through whichever discovery provider knows its ids; with no provider to say, a series is only ever partly available. Posters of requested and watchlisted titles are kept in the server's image cache when they're added.

Requesters and administrators get notifications in the bell: a request approved, rejected, changed by an administrator, partly or fully available, or failed, and for administrators, a request waiting.

A notifier plugin can announce requests elsewhere (a chat channel, a push service, email) by consuming the `request-changed` event ([`PLUGINS.md`](PLUGINS.md#requests)). Grant it, in Administration → Plugins → Access, the users whose requests it may announce: a request is its requester's, so no plugin hears of one unless granted.

## Problem reports

Viewers tell administrators what's wrong with something in the library, and administrators work through what they're told. It stands in for Seerr's Issues for a household that only uses NoFlex.

- **Reporting.** **Report a problem** is on every title's and episode's page and in the player's menu. A viewer picks Video, Audio, Subtitles, Won't play, Wrong title or details, or Other, and may say more. The report captures the rest on its own and shows it in one line: the title (and the episode), the version and file, the app and device, and from the player, where they were, the audio and subtitle tracks, and whether it played directly or was transcoded, and why. It names NoFlex's own titles and files, never a metadata provider's.
- **One report per problem.** While a report of the same category about the same title or episode is open, reporting it again joins it: the dialog says someone already reported it and offers to add what the viewer sees, and they then follow it as the reporter does.
- **Who may report** is part of the request policy: **Can report problems**, on by default, in Administration → Requests → Settings and per user in Administration → Users. Guests can't report.
- **Administration → Reports** lists them, open or resolved, by category and library, with the open count beside it in the navigation. A report shows what was captured and its thread, where the reporter, everyone who joined and administrators all write. **Play from here** opens the player where the viewer was. The shortcuts for its category open the fix that already exists: for the wrong title or details, the title's admin sheet, where **Fix match** is; for a file, the sheet's rescan and re-analysis.
- **Resolve** takes an optional note its followers see, and **Reopen** opens it again. Reopening one while a newer report of the same problem is open is refused: add to that one instead. A report whose file was replaced, removed or analysed again since says so, and stays open until someone resolves it.
- **Notifications** come in the bell, live: administrators hear of each new report and each comment; the reporter and everyone who joined hear of comments, and of it being resolved or reopened.

A notifier plugin can announce reports elsewhere by consuming the `report-changed` event ([`PLUGINS.md`](PLUGINS.md#problem-reports)). As with requests, grant it the users whose reports it may announce.

## Skip markers

Players offer to skip a recap, intro, credits or preview, and each viewer chooses per kind whether to be asked, skip automatically, or never be offered (Account → Playback preferences). An automatic skip happens once per playthrough: seeking back into the part plays it.

Markers come from, most trusted first: an administrator's own (the title's admin sheet), the file's chapter names, a marker provider, and the server's own audio and picture detection.

- **TheIntroDB** (`theintrodb`) times intros, recaps, credits and previews by TMDb, TheTVDB or IMDb id and runtime. It's on by default and needs no key; a key from theintrodb.org raises its limits. Markers timed on a release more than five minutes longer or shorter keep their intros and recaps but drop credits and previews, as those would fall in the wrong place.
- Administration → Playback → Skip markers turns providers off, and chooses when the server's own detection runs: always, only for what no provider knows (saving the decoding), or never. Answers are asked for again a month after a find, a week after nothing, and daily for recent releases.
- A title's admin sheet shows whose markers it has and when they were fetched, and fetches them again.

## Books and audiobooks

An **Audiobooks** library holds recordings (M4B, M4A, MP3, FLAC, Ogg, Opus, AAC, WMA); a **Books** library holds ebooks (EPUB, PDF, MOBI, AZW3, CBZ). A mixed library takes `.m4b`, `.epub`, `.azw3` and `.mobi` as books.

- **An audiobook is its folder**, and `Disc 1`, `CD 2` folders inside it are parts of it. Parts play in disc and track order when every part is tagged, otherwise by name. Recordings by different narrators in one folder become one book's editions, named after the narrator.
- **What names a book**, first to last: a Calibre or Audiobookshelf `metadata.opf` beside it, `desc.txt` and `reader.txt`, what the files carry, then the file and folder names. Files carry an EPUB's package metadata, a MOBI or AZW3's Kindle headers, a CBZ's `ComicInfo.xml` (its series and number place it in a series) and a PDF's document information and XMP, or an audiobook's tags. A PDF's values are often left behind by the tool that made it ("Microsoft Word - draft.docx", "Administrator"), so those are ignored, and a PDF whose metadata sits in compressed object streams is named by its file.
- **Chapters** are a recording's own, carried across its parts, or one per part when it has none.
- **Covers** beside the book win; otherwise the EPUB's cover or the first part's embedded art is used.
- ISBNs, ASINs and Gutenberg ids found in the files are sent to the providers, which match them exactly; a provider's match then replaces what the files said.

| Plugin | For | Notes |
| --- | --- | --- |
| Open Library (`openlibrary`) | Ebooks; audiobooks by ISBN | No key. First for ebooks. |
| Google Books (`googlebooks`) | Ebooks; audiobooks by ISBN | Needs your own API key, and is off until you set one: NoFlex has no shared key, and Google's anonymous quota runs out. Create one in the [Google Cloud console](https://console.cloud.google.com) with the Books API enabled (APIs & Services → Credentials), then set it in Administration → Plugins; on NixOS, also set `services.noflex.plugins.googlebooks.enable = true`. Descriptions, categories, page counts, large covers. |
| Project Gutenberg (`gutenberg`) | Gutenberg's own ebooks | No key. Matched by the ebook's Gutenberg id. |
| Audnexus (`audnexus`) | Audiobooks by ASIN | No key. Readers, series, chapters, covers and author photos from Audible's catalogue, in the storefront the `region` setting names. First for audiobooks; a book it can't fetch just now goes to the next provider. |
| MusicBrainz (`musicbrainz`) | Audiobooks | No key. Readers, series, and chapters from a release's tracks. |
| Apple Books (`itunes`) | Audiobooks | No key. Covers and descriptions; no narrators or chapters. |
| Wikidata (`wikidata`) | Series and order | No key. Fills in; found by ISBN or another catalogue's id, never by title. |
| ISFDB (`isfdb`) | SF, fantasy and horror series | No key. Fills in, by ISBN or an ISFDB id. |
| BookBrainz (`bookbrainz`) | Ids | No key. Fills in, by the BookBrainz ids Wikidata links: the other catalogues' ids BookBrainz links, and a series without its place in it when no one else named one. |

A provider's match wins a book whole, in the order above for each kind. Then the providers that fill in (all of these but MusicBrainz and Apple Books) are asked, by the book's ids, for what the match left empty: a series and its place in it from Wikidata or ISFDB when the matching catalogue has none, a description from Google Books, chapters from Audnexus when another provider matched the recording. Administration → Background tasks shows it as **Filling in details**, and the book credits each provider that added something.

A provider's chapters replace a recording's only when they were timed for a recording of the same length (allowing for a publisher's brand intro and outro, which shift them), and never chapters an administrator set by hand from the edition's admin sheet.

## Music apps (OpenSubsonic)

Most third-party music apps speak Subsonic: Symfonium, Amperfy, Feishin, Supersonic, play:Sub, Tempo, DSub and many more. The OpenSubsonic plugin (`opensubsonic`) serves that API from your music library at `/rest/`, so those apps can browse, search, stream and download it, star and rate, keep playlists, and pick up a queue saved on another device.

**Apps sign in with an API key, never a password.** The plugin speaks OpenSubsonic's API key sign-in only, so an app must support it (look for "API key" in its server settings). An app that can only send a username and password, or a token made from one, is refused with a message saying to use a key, and a password typed into it never reaches the server's sign-in.

To set it up:

1. **Load the plugin.** It ships with the server. On NixOS it's off by default: set `services.noflex.plugins.opensubsonic.enable = true`.
2. **Grant its mount.** In Administration → Plugins, open OpenSubsonic's **Access** and turn on **Serve it** under *Apps outside NoFlex*. Until you do, `/rest/` answers nothing.
3. **Make a key for the app.** Each person, in their account under Devices → API keys, makes a key, choosing **Music apps only** under *Opens*. A music key opens the Subsonic API and nothing else: it can't reach the rest of NoFlex. The key is shown once; copy it into the app. A full-access key works too, but a music key is the one to hand an app.
4. **In the app**, enter the server's address (the one you open NoFlex at, without `/rest`) and the API key. Leave the username and password empty.

What the app sees is what that person sees in NoFlex: only the libraries they're allowed, with their own stars, ratings, plays and playlists. Plays count as plays everywhere, and a scrobbling plugin hears of them. Revoking the key in Devices signs the app out at once; the list shows when each key was last used.

Things to know:

- **Formats.** A track plays as stored unless the app asks for less. An app asking for Opus gets Opus, for AAC gets AAC, for MP3 gets MP3, and a bitrate limit encodes AAC at it. Encodes are made once and kept in the audio cache, so seeking in them is free. An administrator's quality limits for that person hold here too.
- **Guessing keys** locks the guessing device out for a while, as wrong passwords do; other devices aren't affected.
- **Seeking before an encode is made.** An app that asks for an encode from a time (OpenSubsonic's `transcodeOffset`) gets one starting there; the file as stored is always sent whole, to seek in by bytes.
- **Scanning.** Apps see whether a scan is running, and an administrator's app can start one of every music library.
- Playback on the server itself ("jukebox"), podcasts, internet radio, bookmarks, shares and managing users aren't offered: apps asking find each empty.

## Playlist files (M3U)

Playlists move between NoFlex and other players as `.m3u` and `.m3u8` files.

- **Import** (Music → Playlists → Import, on the web and in the app) makes a new playlist of the file. Each entry is matched to a track you can play: first by its path, relative to any music library's folder (absolute paths, relative ones, Windows backslashes, `file://` and percent-encoded paths all work, and case is ignored where nothing matches exactly), then by its `#EXTINF` line's artist, title and length. The file may be UTF-8 or Latin-1. What matched nothing is listed when the import ends; a file where nothing matched makes no playlist.
- **Export** (a playlist's page on the web, its ⋯ menu in the app) saves an M3U8: `#EXTINF` with each track's length, artist and title, then its path relative to its library's folder, with forward slashes. Saved in that folder, it plays in another player reading the same disks, and it imports back into NoFlex from anywhere. It never holds the server's absolute paths or stream links. A smart playlist exports the tracks its rules find now; albums and artists added to a playlist are left out.
- Playlist files found in a library's folders aren't imported by a scan.
