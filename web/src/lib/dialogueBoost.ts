// SPDX-License-Identifier: AGPL-3.0-only
//
// Dialogue boost shaped in the browser: the chain the server runs for devices
// that can't (`dialogue_boost_filter` in noflex-transcoder/src/ffmpeg_argv.rs),
// built from Web Audio nodes over the player's `<video>`.

const toDb = (gain: number) => 20 * Math.log10(gain);
const toGain = (db: number) => 10 ** (db / 20);

/**
 * Whether this browser shapes a `<video>`'s sound itself. Without Media Source
 * the element plays HLS natively, and Safari hands Web Audio none of its sound.
 */
export function shapesSound(): boolean {
  return typeof AudioContext !== "undefined" && (typeof MediaSource !== "undefined" || "ManagedMediaSource" in globalThis);
}

/**
 * The gain a `DynamicsCompressorNode` adds by itself, in dB. Every browser
 * runs Chromium's kernel, which lifts the output by the gain a full-scale input
 * loses, to the power 0.6; the server's compressor adds only the makeup it's
 * given, so the chain takes this back off.
 */
export function compressorMakeupDb(thresholdDb: number, kneeDb: number, ratio: number): number {
  const threshold = toGain(thresholdDb);
  const kneeEnd = toGain(thresholdDb + kneeDb);
  const knee = (x: number, k: number) => (x < threshold ? x : threshold + (1 - Math.exp(-k * (x - threshold))) / k);
  const slope = (x: number, k: number) => {
    if (x < threshold) return 1;
    const x2 = x * 1.001;
    return (toDb(knee(x2, k)) - toDb(knee(x, k))) / (toDb(x2) - toDb(x));
  };
  // The knee's curvature is found as the kernel finds it, so the slope at its end is 1 / ratio.
  let low = 0.1, high = 10_000, k = 5;
  for (let i = 0; i < 15; i++) {
    if (slope(kneeEnd, k) < 1 / ratio) high = k;
    else low = k;
    k = Math.sqrt(low * high);
  }
  const fullScaleDb = 1 >= kneeEnd ? toDb(knee(kneeEnd, k)) + (0 - toDb(kneeEnd)) / ratio : toDb(knee(1, k));
  return -0.6 * fullScaleDb;
}

/** A compressor as `acompressor` and `alimiter` are set, with the browser's own makeup taken back off. */
function compressor(context: AudioContext, options: DynamicsCompressorOptions & { threshold: number; knee: number; ratio: number }, makeupDb = 0): [DynamicsCompressorNode, GainNode] {
  const node = new DynamicsCompressorNode(context, options);
  const gain = new GainNode(context, { gain: toGain(makeupDb - compressorMakeupDb(options.threshold, options.knee, options.ratio)) });
  node.connect(gain);
  return [node, gain];
}

/**
 * The boost over one `<video>`. Its sound runs through the context from the
 * first time boost is on to the end, since an element can be connected only
 * once: off, it goes straight out.
 */
export class DialogueBoost {
  readonly #context: AudioContext;
  readonly #source: MediaElementAudioSourceNode;
  readonly #downmix: ChannelSplitterNode;
  readonly #shaping: AudioNode;

  private constructor(context: AudioContext, video: HTMLMediaElement) {
    this.#context = context;
    this.#source = context.createMediaElementSource(video);

    // Surround comes down to stereo with the centre, where speech is, at full
    // weight. Browsers order 5.1 and 7.1 L R C LFE SL SR, and six outputs drop
    // 7.1's back pair, as the server does; the LFE is left out.
    this.#downmix = new ChannelSplitterNode(context, { numberOfOutputs: 6 });
    const stereo = new ChannelMergerNode(context, { numberOfInputs: 2 });
    for (const [from, to, weight] of [[0, 0, 0.6], [2, 0, 1], [4, 0, 0.4], [1, 1, 0.6], [2, 1, 1], [5, 1, 0.4]]) {
      this.#downmix.connect(new GainNode(context, { gain: weight }), from).connect(stereo, 0, to);
    }

    const highpass = new BiquadFilterNode(context, { type: "highpass", frequency: 120, Q: Math.SQRT1_2 });
    const presence = new BiquadFilterNode(context, { type: "peaking", frequency: 2500, Q: 0.9, gain: 4 });
    // ffmpeg's knee of 2.82843 is 9 dB wide.
    const [compress, makeup] = compressor(context, { threshold: -24, knee: 9, ratio: 3, attack: 0.01, release: 0.25 }, 6);
    const [limit, ceiling] = compressor(context, { threshold: -1, knee: 0, ratio: 20, attack: 0, release: 0.05 });
    stereo.connect(highpass);
    highpass.connect(presence).connect(compress);
    makeup.connect(limit);
    ceiling.connect(context.destination);
    this.#shaping = highpass;
    this.#source.connect(context.destination);
  }

  /**
   * Take over `video`'s sound once an `AudioContext` may run: until a gesture
   * lets it, the element keeps playing as it is rather than falling silent.
   * Resolves null if `signal` aborts first.
   */
  static async attach(video: HTMLMediaElement, signal: AbortSignal): Promise<DialogueBoost | null> {
    const context = new AudioContext();
    await new Promise<void>((resolve) => {
      const kinds = ["pointerdown", "keydown"] as const;
      const settle = () => {
        if (context.state !== "running" && !signal.aborted) return;
        for (const kind of kinds) removeEventListener(kind, resume, true);
        signal.removeEventListener("abort", settle);
        resolve();
      };
      const resume = () => { context.resume().then(settle, () => {}); };
      for (const kind of kinds) addEventListener(kind, resume, true);
      signal.addEventListener("abort", settle);
      resume();
    });
    if (signal.aborted) {
      void context.close();
      return null;
    }
    return new DialogueBoost(context, video);
  }

  /** Shape the sound or let it through; `channels` is how many the stream carries. */
  set(on: boolean, channels: number): void {
    this.#source.disconnect();
    this.#source.connect(!on ? this.#context.destination : channels > 2 ? this.#downmix : this.#shaping);
  }

  close(): void {
    void this.#context.close();
  }
}
