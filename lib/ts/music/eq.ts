// SPDX-License-Identifier: AGPL-3.0-only
//
// The ten-band equalizer: octave-spaced peaking filters with a preamp, the
// presets, and the curve they make, worked out with the same RBJ cookbook
// filter Web Audio's `BiquadFilterNode` uses, so what the settings draw is
// what plays. Pure, so the node tests hold it.

/** Centre frequencies, Hz: ISO octaves from 31 Hz to 16 kHz. */
export const BANDS: readonly number[] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/** An octave wide at each band: Q = √2. */
export const Q = Math.SQRT2;
/** How far a band or the preamp moves either way, dB. */
export const RANGE_DB = 12;

export interface Equalizer {
  enabled: boolean;
  preampDb: number;
  /** One gain per band, dB. */
  gains: number[];
}

export interface Preset { id: string; label: string; gains: readonly number[] }

export const PRESETS: readonly Preset[] = [
  { id: "flat", label: "Flat", gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  { id: "bass", label: "Bass boost", gains: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0] },
  { id: "less-bass", label: "Bass reducer", gains: [-6, -5, -4, -2, 0, 0, 0, 0, 0, 0] },
  { id: "treble", label: "Treble boost", gains: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6] },
  { id: "less-treble", label: "Treble reducer", gains: [0, 0, 0, 0, 0, -1, -2, -4, -5, -6] },
  { id: "vocal", label: "Vocal", gains: [-2, -2, -1, 1, 3, 4, 3, 1, 0, -1] },
  { id: "loudness", label: "Loudness", gains: [5, 4, 2, 0, -1, -1, 0, 2, 4, 5] },
  { id: "acoustic", label: "Acoustic", gains: [4, 3, 2, 1, 1, 1, 2, 3, 3, 2] },
  { id: "electronic", label: "Electronic", gains: [4, 4, 1, 0, -2, 1, 0, 1, 4, 5] },
  { id: "rock", label: "Rock", gains: [4, 3, 2, 1, -1, -1, 1, 2, 3, 4] },
  { id: "classical", label: "Classical", gains: [4, 3, 2, 1, -1, -1, 0, 2, 3, 4].map((gain) => Math.round(gain * 0.75)) },
  { id: "jazz", label: "Jazz", gains: [3, 2, 1, 2, -1, -1, 0, 1, 2, 3] },
  { id: "hip-hop", label: "Hip-hop", gains: [5, 4, 1, 3, -1, -1, 1, -1, 2, 3] },
  { id: "spoken", label: "Spoken word", gains: [-4, -3, -1, 0, 2, 4, 4, 3, 1, -2] },
];

export const FLAT: Equalizer = { enabled: false, preampDb: 0, gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] };

const clampDb = (db: number): number => Math.min(RANGE_DB, Math.max(-RANGE_DB, Number.isFinite(db) ? db : 0));

/** `eq` with every gain in range and one per band. */
export function normalize(eq: Partial<Equalizer> | null | undefined): Equalizer {
  return {
    enabled: !!eq?.enabled,
    preampDb: clampDb(eq?.preampDb ?? 0),
    gains: BANDS.map((_, index) => clampDb(eq?.gains?.[index] ?? 0)),
  };
}

/** What each `BiquadFilterNode` is set to: peaking at its band, flat while the equalizer is off. */
export function bandSetup(eq: Equalizer): { type: "peaking"; frequency: number; Q: number; gain: number }[] {
  return BANDS.map((frequency, index) => ({ type: "peaking", frequency, Q, gain: eq.enabled ? clampDb(eq.gains[index] ?? 0) : 0 }));
}

/** The preamp's gain, dB: nothing while the equalizer is off. */
export const preampOf = (eq: Equalizer): number => (eq.enabled ? clampDb(eq.preampDb) : 0);

/** The preset these gains are, or null for a custom curve. */
export function presetOf(gains: readonly number[]): Preset | null {
  return PRESETS.find((preset) => preset.gains.every((gain, index) => Math.abs(gain - (gains[index] ?? 0)) < 0.05)) ?? null;
}

/** One peaking filter's gain at `frequency`, dB (RBJ cookbook, as the Web Audio spec defines it). */
export function peakingDb(centre: number, q: number, gainDb: number, frequency: number, sampleRate: number): number {
  if (gainDb === 0) return 0;
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * Math.min(centre, sampleRate / 2)) / sampleRate;
  const alpha = Math.sin(w0) / (2 * q);
  const b0 = 1 + alpha * a, b1 = -2 * Math.cos(w0), b2 = 1 - alpha * a;
  const a0 = 1 + alpha / a, a1 = -2 * Math.cos(w0), a2 = 1 - alpha / a;
  const w = (2 * Math.PI * frequency) / sampleRate;
  // |H(e^jw)|² from the numerator's and denominator's real and imaginary parts.
  const cos1 = Math.cos(w), cos2 = Math.cos(2 * w), sin1 = Math.sin(w), sin2 = Math.sin(2 * w);
  const nr = b0 + b1 * cos1 + b2 * cos2, ni = -(b1 * sin1 + b2 * sin2);
  const dr = a0 + a1 * cos1 + a2 * cos2, di = -(a1 * sin1 + a2 * sin2);
  return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
}

/** The whole chain's gain at each of `frequencies`, dB: every band and the preamp. */
export function response(eq: Equalizer, frequencies: readonly number[], sampleRate = 48_000): number[] {
  const bands = bandSetup(eq);
  const preamp = preampOf(eq);
  return frequencies.map((frequency) => preamp + bands.reduce((sum, band) => sum + peakingDb(band.frequency, band.Q, band.gain, frequency, sampleRate), 0));
}

/** `count` frequencies spaced evenly on a log scale over the audible range, for drawing the curve. */
export function logFrequencies(count: number, low = 20, high = 20_000): number[] {
  return Array.from({ length: count }, (_, index) => low * (high / low) ** (index / Math.max(1, count - 1)));
}

/** The loudest the equalizer makes any frequency, dB: what the limiter guards against. */
export function maxBoostDb(eq: Equalizer, sampleRate = 48_000): number {
  if (!eq.enabled) return 0;
  return Math.max(...response(eq, logFrequencies(96), sampleRate));
}
