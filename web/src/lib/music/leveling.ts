// SPDX-License-Identifier: AGPL-3.0-only
//
// Loudness leveling: the gain that brings a track (or its album) to the
// server's -18 LUFS reference, from what the loudness sweep measured, else
// the file's ReplayGain tags, and whether a gain that raises the level needs
// the limiter to keep the true peak under full scale. Pure, so the node tests
// hold the rules.

export type LevelingMode = "off" | "track" | "album" | "auto";

/** `MusicLoudness`, as much of it as leveling reads. */
export interface Measured {
  trackGainDb: number;
  truePeakDb: number;
  albumGainDb?: number | null;
  albumTruePeakDb?: number | null;
}

/** `ReplayGainTags`: gains in dB, peaks as linear amplitude. */
export interface Tagged {
  trackGainDb?: number | null;
  trackPeak?: number | null;
  albumGainDb?: number | null;
  albumPeak?: number | null;
}

export interface Level {
  /** The gain to apply, dB; 0 when leveling is off or nothing is known. */
  gainDb: number;
  /** The track's (or album's) true peak after the gain, dBTP; null when unknown. */
  peakDb: number | null;
  /** What the gain came from. */
  by: "track" | "album" | null;
}

/** How far under full scale a raised peak is held, dBTP. */
export const CEILING_DB = -1;

const toDb = (amplitude: number): number => 20 * Math.log10(Math.max(amplitude, 1e-6));
export const dbToGain = (db: number): number => 10 ** (db / 20);

/**
 * Whether automatic leveling takes the album's gain: the track is heard as
 * its album runs, in order, beside a neighbour from the same album.
 */
export function inAlbumOrder(album: string | null | undefined, neighbours: readonly (string | null | undefined)[], shuffled: boolean): boolean {
  return !shuffled && !!album && neighbours.some((other) => other === album);
}

/** The gain for one track under `mode`; `albumOrder` is `inAlbumOrder`'s answer, for `auto`. */
export function level(mode: LevelingMode, measured: Measured | null | undefined, tagged: Tagged | null | undefined, albumOrder: boolean): Level {
  if (mode === "off") return { gainDb: 0, peakDb: null, by: null };
  const album = mode === "album" || (mode === "auto" && albumOrder);
  if (measured) {
    if (album && measured.albumGainDb != null) {
      return { gainDb: measured.albumGainDb, peakDb: measured.albumGainDb + (measured.albumTruePeakDb ?? measured.truePeakDb), by: "album" };
    }
    return { gainDb: measured.trackGainDb, peakDb: measured.trackGainDb + measured.truePeakDb, by: "track" };
  }
  if (tagged) {
    if (album && tagged.albumGainDb != null) {
      const peak = tagged.albumPeak ?? tagged.trackPeak;
      return { gainDb: tagged.albumGainDb, peakDb: peak != null ? tagged.albumGainDb + toDb(peak) : null, by: "album" };
    }
    if (tagged.trackGainDb != null) {
      return { gainDb: tagged.trackGainDb, peakDb: tagged.trackPeak != null ? tagged.trackGainDb + toDb(tagged.trackPeak) : null, by: "track" };
    }
  }
  return { gainDb: 0, peakDb: null, by: null };
}

/**
 * Whether the limiter must hold the output under `CEILING_DB`: when leveling
 * or the equalizer (`boostDb`, its loudest point with the preamp) raises a
 * peak past it. An unknown peak raised at all counts as reaching it.
 */
export function needsLimiter(level: Level, boostDb = 0): boolean {
  const boost = Math.max(0, boostDb);
  if (level.peakDb == null) return level.gainDb + boost > 0;
  return level.peakDb + boost > CEILING_DB;
}

/** The leveling gain as the output line says it: `−4.2 dB`, `+1.5 dB`. */
export function gainLabel(db: number): string {
  const rounded = Math.round(db * 10) / 10;
  if (rounded === 0) return "0 dB";
  return `${rounded > 0 ? "+" : "−"}${Math.abs(rounded).toFixed(1)} dB`;
}
