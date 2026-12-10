// SPDX-License-Identifier: AGPL-3.0-only

//! Moods and styles heard zero-shot: each tag is one or more captions the
//! text tower embeds once, and a track carries a tag when CLAP, scoring the
//! track against every caption of its bank as it was trained to (a softmax
//! of cosines at its learned temperature), puts enough of its belief on that
//! tag's captions.
//!
//! The banks, captions and thresholds belong to the pinned model. They were
//! set on 29 CC-BY production-music tracks across some 20 styles (Kevin
//! MacLeod's: jazz, chiptune, solo piano, funk, orchestral, polka, ambient,
//! rock, …) and four clips that aren't music (speech, a squeak, a start-up
//! chime): at these thresholds 21 of the 29 get a mood and 17 a style, the
//! style their catalogue's genre or "cinematic" for its film cues, and none
//! of the four a style. Captions that are near synonyms of another tag
//! ("suspenseful", "cheerful") drew most tracks to themselves and were
//! dropped; synonyms of one tag share its belief. Measure again before
//! changing them.

use noflex_storage::music_sonic::{MOOD_TAG_NAMESPACE, STYLE_TAG_NAMESPACE, SonicTag};

/// `exp(logit_scale_a)` of LAION's `larger_clap_music_and_speech`: the
/// temperature its audio-to-text scores were trained at.
const LOGIT_SCALE: f32 = 27.44;
/// Most tags of one bank a track carries.
const MOST: usize = 2;

/// One tag: its slug, its name, and the words its captions are made of.
type Entry = (&'static str, &'static str, &'static [&'static str]);

/// Tags of one namespace, scored against each other.
pub(crate) struct Bank {
    namespace: &'static str,
    /// `{}` is each word.
    template: &'static str,
    /// The share of the bank's belief a tag needs.
    threshold: f32,
    tags: &'static [Entry],
}

const MOODS: Bank = Bank {
    namespace: MOOD_TAG_NAMESPACE,
    template: "This is a {} song.",
    threshold: 0.45,
    tags: &[
        ("energetic", "Energetic", &["energetic"]),
        ("calm", "Calm", &["calm", "relaxing", "peaceful", "chill"]),
        ("melancholic", "Melancholic", &["sad", "melancholic"]),
        ("happy", "Happy", &["happy"]),
        ("aggressive", "Aggressive", &["aggressive", "angry"]),
        ("romantic", "Romantic", &["romantic"]),
        ("dark", "Dark", &["dark"]),
        ("dreamy", "Dreamy", &["dreamy"]),
        ("uplifting", "Uplifting", &["uplifting"]),
        ("epic", "Epic", &["epic"]),
        ("mysterious", "Mysterious", &["mysterious"]),
        ("playful", "Playful", &["playful"]),
        ("tense", "Tense", &["tense"]),
        ("groovy", "Groovy", &["groovy"]),
        ("nostalgic", "Nostalgic", &["nostalgic"]),
    ],
};

const STYLES: Bank = Bank {
    namespace: STYLE_TAG_NAMESPACE,
    template: "This audio is a {} song.",
    threshold: 0.5,
    tags: &[
        ("rock", "Rock", &["rock"]),
        ("pop", "Pop", &["pop"]),
        ("jazz", "Jazz", &["jazz"]),
        ("blues", "Blues", &["blues"]),
        ("classical", "Classical", &["classical"]),
        ("electronic", "Electronic", &["electronic"]),
        ("techno", "Techno", &["techno"]),
        ("house", "House", &["house"]),
        ("ambient", "Ambient", &["ambient"]),
        ("hip-hop", "Hip Hop", &["hip hop", "rap"]),
        ("r-and-b", "R&B", &["r&b"]),
        ("soul", "Soul", &["soul"]),
        ("funk", "Funk", &["funk"]),
        ("disco", "Disco", &["disco"]),
        ("reggae", "Reggae", &["reggae"]),
        ("country", "Country", &["country"]),
        ("folk", "Folk", &["folk"]),
        ("metal", "Metal", &["heavy metal"]),
        ("punk", "Punk", &["punk"]),
        ("indie", "Indie", &["indie rock"]),
        ("latin", "Latin", &["latin"]),
        ("bossa-nova", "Bossa Nova", &["bossa nova"]),
        ("orchestral", "Orchestral", &["orchestral"]),
        ("cinematic", "Cinematic", &["cinematic"]),
        ("piano", "Piano", &["solo piano"]),
        ("acoustic", "Acoustic", &["acoustic"]),
        ("gospel", "Gospel", &["gospel"]),
        ("opera", "Opera", &["opera"]),
        ("dubstep", "Dubstep", &["dubstep"]),
        ("drum-and-bass", "Drum and Bass", &["drum and bass"]),
        ("trance", "Trance", &["trance"]),
        ("lo-fi", "Lo-Fi", &["lo-fi"]),
        ("chiptune", "Chiptune", &["chiptune"]),
        ("synthwave", "Synthwave", &["synthwave"]),
        ("new-age", "New Age", &["new age"]),
        ("swing", "Swing", &["swing"]),
        ("trip-hop", "Trip Hop", &["trip hop"]),
        ("ska", "Ska", &["ska"]),
        ("lounge", "Lounge", &["lounge"]),
        ("industrial", "Industrial", &["industrial"]),
        ("k-pop", "K-Pop", &["k-pop"]),
        ("afrobeat", "Afrobeat", &["afrobeat"]),
    ],
};

/// Every bank a track is tagged from.
pub(crate) const BANKS: [Bank; 2] = [MOODS, STYLES];

/// Every caption of `banks`, bank by bank and tag by tag, for the text
/// tower to embed in this order.
pub(crate) fn captions(banks: &[Bank]) -> Vec<String> {
    banks
        .iter()
        .flat_map(|bank| {
            bank.tags.iter().flat_map(|(_, _, words)| {
                words.iter().map(|word| bank.template.replace("{}", word))
            })
        })
        .collect()
}

/// What tags `banks` give: a hash of every bank's namespace, template,
/// threshold and tags, with [`LOGIT_SCALE`] and [`MOST`]. A track tagged
/// under another is tagged again from its kept vector, so changing a
/// caption or threshold retags the library without hearing it again.
pub(crate) fn version(banks: &[Bank]) -> String {
    use sha2::Digest as _;
    let mut hash = sha2::Sha256::new();
    hash.update(format!("{LOGIT_SCALE}|{MOST}"));
    for bank in banks {
        hash.update(format!(
            "|{}|{}|{}",
            bank.namespace, bank.template, bank.threshold
        ));
        for (slug, display, words) in bank.tags {
            hash.update(format!("|{slug}:{display}:{}", words.join(",")));
        }
    }
    hash.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The text tower's vectors of [`captions`], ready to score tracks against.
pub(crate) struct Prompts {
    banks: &'static [Bank],
    /// Unit length, one per caption, in [`captions`] order.
    vectors: Vec<Vec<f32>>,
}

impl Prompts {
    /// `vectors` of `banks`' captions; `None` unless there's one for each.
    pub(crate) fn new(banks: &'static [Bank], vectors: Vec<Vec<f32>>) -> Option<Self> {
        (vectors.len() == captions(banks).len()).then_some(Self { banks, vectors })
    }

    /// The tags `track` (unit length) carries, most believed first in each
    /// bank, weighted by that belief.
    pub(crate) fn tags(&self, track: &[f32]) -> Vec<SonicTag> {
        let mut out = Vec::new();
        let mut vectors = self.vectors.iter();
        for bank in self.banks {
            let words: usize = bank.tags.iter().map(|(_, _, words)| words.len()).sum();
            let logits: Vec<f32> = vectors
                .by_ref()
                .take(words)
                .map(|caption| LOGIT_SCALE * dot(track, caption))
                .collect();
            let peak = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let exp: Vec<f32> = logits.iter().map(|z| (z - peak).exp()).collect();
            let total: f32 = exp.iter().sum();
            if !total.is_finite() || total <= 0.0 {
                continue;
            }
            let mut beliefs = exp.iter().map(|e| e / total);
            let mut scored: Vec<(f32, &Entry)> = bank
                .tags
                .iter()
                .map(|tag| (beliefs.by_ref().take(tag.2.len()).sum(), tag))
                .collect();
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            out.extend(
                scored
                    .into_iter()
                    .take(MOST)
                    .filter(|(belief, _)| *belief >= bank.threshold)
                    .map(|(belief, (slug, display, _))| SonicTag {
                        namespace: bank.namespace.to_string(),
                        slug: (*slug).to_string(),
                        display: (*display).to_string(),
                        weight: belief,
                    }),
            );
        }
        out
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit vector on axis `n` of `width`.
    fn axis(n: usize, width: usize) -> Vec<f32> {
        let mut v = vec![0.0; width];
        v[n % width] = 1.0;
        v
    }

    #[test]
    fn every_caption_has_its_template_and_every_slug_is_unique() {
        let all = captions(&BANKS);
        assert_eq!(all[0], "This is a energetic song.");
        assert!(all.iter().all(|c| !c.contains("{}")));
        for bank in &BANKS {
            let mut slugs: Vec<_> = bank.tags.iter().map(|t| t.0).collect();
            slugs.sort_unstable();
            slugs.dedup();
            assert_eq!(slugs.len(), bank.tags.len());
            assert!(
                slugs
                    .iter()
                    .all(|s| s.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
            );
        }
    }

    #[test]
    fn a_track_carries_only_what_the_bank_clearly_hears() {
        let width = captions(&BANKS).len();
        // Each caption its own axis, so a track on one caption's axis
        // believes in it alone.
        let vectors: Vec<Vec<f32>> = (0..width).map(|n| axis(n, width)).collect();
        let prompts = Prompts::new(&BANKS, vectors).expect("one per caption");
        // "relaxing" is calm's second caption.
        let calm = prompts.tags(&axis(2, width));
        assert_eq!(calm.len(), 1);
        assert_eq!(
            (calm[0].namespace.as_str(), calm[0].slug.as_str()),
            ("mood", "calm")
        );
        assert!(calm[0].weight > 0.45);

        // Halfway between two styles, neither is clear enough.
        let styles_from = captions(&BANKS[..1]).len();
        let mut between = vec![0.0; width];
        between[styles_from] = 0.5;
        between[styles_from + 1] = 0.5;
        assert!(prompts.tags(&between).is_empty());

        // Silence-like: everything alike, nothing heard.
        let flat = vec![1.0 / (width as f32).sqrt(); width];
        assert!(prompts.tags(&flat).is_empty());
    }

    #[test]
    fn the_version_follows_what_tags_a_track() {
        let now = version(&BANKS);
        assert_eq!(now, version(&BANKS));
        assert_eq!(now.len(), 16);
        let stricter = Bank {
            threshold: 0.6,
            ..MOODS
        };
        assert_ne!(now, version(&[stricter, STYLES]));
        assert_ne!(now, version(&[MOODS]));
    }

    #[test]
    fn prompts_need_a_vector_for_every_caption() {
        assert!(Prompts::new(&BANKS, vec![vec![1.0]; 3]).is_none());
    }
}
