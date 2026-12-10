// SPDX-License-Identifier: AGPL-3.0-only
//
// Names for the server's background sweeps (`serverActivity.tasks`), shared by
// the status indicator and the Indexing tab.

import { subtitleFor } from "$lib/playback.svelte.js";

export const TASK_LABEL: Record<string, string> = {
  METADATA: "Metadata",
  EPISODE_THUMBNAILS: "Episode thumbnails",
  MOVIE_ART: "Film artwork",
  TRICKPLAY: "Seek previews",
  SEGMENTS: "Intros and credits",
  MEDIA_ANALYSIS: "Media analysis",
  PHOTO_IMPORTS: "Photo imports",
  PHOTO_PICTURES: "Photo thumbnails",
  PHOTO_OPTIMIZE: "Storage saver",
  PHOTO_EDITS: "Photo edits",
  PHOTO_ANALYSIS: "Photos",
  PHOTO_PEOPLE: "People and pets",
  PHOTO_UPLOADS: "Unfinished uploads",
  PHOTO_TRASH: "Photos trash",
  PHOTO_ENCRYPTION: "Photos encryption",
  ACCOUNT_PURGE: "Deleted accounts",
  PLUGIN_EVENT_RETENTION: "Plugin event cleanup",
  MUSIC_LOUDNESS: "Music loudness",
  MUSIC_SONIC: "Music sound analysis",
  MUSIC_WAVEFORMS: "Music waveforms",
};

export const TASK_ABOUT: Record<string, string> = {
  METADATA: "Matches new titles with metadata providers, then fills in artwork and ratings.",
  EPISODE_THUMBNAILS: "Grabs a frame for episodes whose files bring no thumbnail.",
  MOVIE_ART: "Makes a poster and backdrop for films nothing else has art for.",
  TRICKPLAY: "Renders the previews shown while seeking.",
  SEGMENTS: "Finds intros, recaps and credits so they can be skipped.",
  MEDIA_ANALYSIS: "Runs plugins with permission to analyse media.",
  PHOTO_IMPORTS: "Brings Google Takeouts and attached server folders into people’s Photos libraries.",
  PHOTO_PICTURES: "Makes thumbnails and previews of new photos and videos, and cuts out motion clips.",
  PHOTO_OPTIMIZE: "Makes smaller copies of photos and videos that browsers play, and removes originals once their copies check out.",
  PHOTO_EDITS: "Renders photos as they were edited.",
  PHOTO_ANALYSIS: "Reads people’s photos for search, faces, pets, text and places.",
  PHOTO_PEOPLE: "Groups the faces and animals found in people’s photos into people and pets.",
  PHOTO_UPLOADS: "Clears photo uploads left unfinished for too long, freeing what they reserved.",
  PHOTO_TRASH: "Deletes photos that have been in the trash for 30 days.",
  PHOTO_ENCRYPTION: "Encrypts or decrypts a Photos library’s files on disk after its owner changes the setting.",
  ACCOUNT_PURGE: "Removes the activity and files deleted accounts left behind.",
  PLUGIN_EVENT_RETENTION: "Removes expired plugin notifications and idle delivery cursors.",
  MUSIC_LOUDNESS: "Measures each track’s loudness, so music plays at one level and sweet fades follow how tracks end and begin.",
  MUSIC_SONIC: "Listens to each track to find music that sounds alike, and the moods and styles it hears.",
  MUSIC_WAVEFORMS: "Reads how loud each track is along its length, for the waveform players draw as a seek bar.",
};

export const STEP_LABEL: Record<string, string> = {
  MATCHING_TITLES: "Matching films and series",
  MATCHING_SEASONS: "Matching seasons",
  MATCHING_EPISODES: "Matching episodes",
  FETCHING_ARTWORK: "Fetching artwork",
  FETCHING_RATINGS: "Fetching ratings",
  FILLING_IN_DETAILS: "Filling in details",
  EPISODE_THUMBNAILS: "Making episode thumbnails",
  MOVIE_ART: "Making film artwork",
  TRICKPLAY: "Rendering seek previews",
  AUDIO_PRINTS: "Fingerprinting episode audio",
  DETECTING_SEGMENTS: "Comparing episodes",
  READING_CREDITS: "Reading credits from the picture",
  ANALYSING_MEDIA: "Analysing media",
  LISTING_PHOTOS: "Reading what an import holds",
  IMPORTING_PHOTOS: "Importing photos",
  PHOTO_PICTURES: "Making thumbnails and previews",
  PHOTO_OPTIMIZING: "Making smaller copies",
  PHOTO_DISCARDING: "Checking copies and removing originals",
  PHOTO_EDITING: "Rendering edits",
  ANALYSING_PHOTOS: "Reading new photos",
  GROUPING_FACES: "Grouping faces and pets",
  CLEARING_UPLOADS: "Clearing unfinished uploads",
  EMPTYING_TRASH: "Emptying the trash",
  CONVERTING_PHOTOS: "Encrypting or decrypting photos",
  PURGING_ACCOUNTS: "Removing what deleted accounts left",
  PRUNING_PLUGIN_EVENTS: "Pruning plugin events",
  MEASURING_LOUDNESS: "Measuring loudness",
  ANALYSING_MUSIC: "Listening to music",
  READING_WAVEFORMS: "Reading waveforms",
};

/** "Andor · S2 · E1, One Year Later" for an episode; a film or series is its title. */
export function workLabel(work: any): string {
  if (!work) return "";
  if (work.kind === "EPISODE" && work.seriesTitle) {
    const title = /^episode \d+$/i.test(work.title) ? "" : work.title;
    return [`${work.seriesTitle} · ${subtitleFor(work)}`, title].filter(Boolean).join(", ");
  }
  if (work.kind === "SEASON" && work.seriesTitle) return `${work.seriesTitle} · ${work.title}`;
  return work.year ? `${work.title} (${work.year})` : work.title;
}

/** "412 of 7,930" when the step knows its size, else "412 done". */
export function stepProgress(run: any): string {
  if (!run) return "";
  if (run.stepTotal != null) return `${run.stepDone.toLocaleString()} of ${run.stepTotal.toLocaleString()}`;
  return run.stepDone ? `${run.stepDone.toLocaleString()} done` : "";
}

/** A run with something in hand, as opposed to a sweep checking and finding nothing. */
export function working(task: any): boolean {
  const run = task?.run;
  return !!run && (!!run.work || run.done > 0 || !!run.waitingSince || (run.stepTotal ?? 0) > 0);
}
