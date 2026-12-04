// SPDX-License-Identifier: AGPL-3.0-only
//
// Which audio and subtitle tracks to start a title on: the viewer's preferred
// languages from their playback preferences, then this device's languages for
// audio, else what the file marks default.

import { audioFormat, languageCode, languageName } from "$lib/format.js";

/** The `playback` preference, as its form in Account → Profile writes it. */
export interface PlaybackPrefs { audioLanguages: string[]; subtitlesOn: boolean; subtitleLanguages: string[] }

export const noPrefs: PlaybackPrefs = { audioLanguages: [], subtitlesOn: false, subtitleLanguages: [] };

export function readPlaybackPrefs(value: any): PlaybackPrefs {
  return {
    audioLanguages: value?.audio?.languages ?? [],
    subtitlesOn: Boolean(value?.subtitles?.enabled),
    subtitleLanguages: value?.subtitles?.languages ?? [],
  };
}

/** This device's languages, most preferred first: what audio tries after the viewer's own. */
export function deviceLanguages(): string[] {
  if (typeof navigator === "undefined") return [];
  return navigator.languages?.length ? [...navigator.languages] : navigator.language ? [navigator.language] : [];
}

// A device says "en-US" where a file says "eng": the region never decides the track.
const base = (code: string) => languageCode(code.replace(/[-_].*$/, ""));
const speaks = (track: any, language: string) => !!track.language && base(track.language) === base(language);

/** Index of the audio stream to start on: the viewer's languages, then the device's; null without any to choose from. */
export function preferredAudio(streams: any[] | null | undefined, prefs: PlaybackPrefs, device = deviceLanguages()): number | null {
  if (!streams?.length) return null;
  const indexed = streams.map((stream, index) => ({ ...stream, index }));
  for (const language of [...prefs.audioLanguages, ...device]) {
    const matching = indexed.filter((stream) => speaks(stream, language));
    if (matching.length) return (matching.find((stream) => stream.default) ?? matching[0]).index;
  }
  return (indexed.find((stream) => stream.default) ?? indexed[0]).index;
}

/** Index of the subtitle track to start on; null for none. */
export function preferredSubtitle(tracks: any[] | null | undefined, prefs: PlaybackPrefs): number | null {
  if (!tracks?.length || !prefs.subtitlesOn) return null;
  const indexed = tracks.map((track, index) => ({ ...track, index }));
  for (const language of prefs.subtitleLanguages) {
    const matching = indexed.filter((track) => speaks(track, language) && !track.forced);
    if (matching.length) return matching[0].index;
  }
  return prefs.subtitleLanguages.length ? null : (indexed.find((track) => track.default && !track.forced) ?? null)?.index ?? null;
}

/** Image subtitles have no text to send, so they can only be burned in. */
export const isImageSubtitle = (track: any) => /pgs|dvd|dvb|vobsub|xsub/i.test(track?.codec ?? "");

export function audioChoices(streams: any[] | null | undefined): { value: string; label: string; hint?: string }[] {
  return (streams ?? []).map((stream, index) => ({
    value: String(index),
    label: languageName(stream.language) || stream.title || `Track ${index + 1}`,
    hint: [languageName(stream.language) && stream.title, audioFormat(stream)].filter(Boolean).join(" · "),
  }));
}

/**
 * A subtitle track's name in every picker: its language, then its own title
 * ("French · VFF", "English · SDH"), since several tracks often share a language.
 */
export function subtitleLabel(track: { language?: string | null; title?: string | null }, index: number): string {
  const language = languageName(track.language);
  const title = track.title?.trim();
  return [language, title && title.toLowerCase() !== language.toLowerCase() ? title : ""].filter(Boolean).join(" · ") || `Track ${index + 1}`;
}

export function subtitleChoices(tracks: any[] | null | undefined): { value: string; label: string; hint?: string }[] {
  return [
    { value: "off", label: "Off" },
    ...(tracks ?? []).map((track, index) => ({
      value: String(index),
      label: subtitleLabel(track, index),
      hint: [track.forced && "Forced", isImageSubtitle(track) && "Burned in"].filter(Boolean).join(" · "),
    })),
  ];
}
