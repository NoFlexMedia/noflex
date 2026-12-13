// SPDX-License-Identifier: AGPL-3.0-only

//! How sure a metadata provider is that a search result is the work a
//! library file names.
//!
//! The host auto-matches a work when the best result's confidence clears
//! [`CONFIDENT`] and leads the runner-up by 0.05, so a confidence has to
//! say two things: whether the result's title and year are the file's,
//! and whether it's the one a library most likely holds among results that
//! match as well. [`confidences`] scores both:
//!
//! - **Title**: titles are compared as [`normalize`]d word lists, so
//!   spelling that filenames can't or don't carry (`&`, `:`, accents,
//!   apostrophes, leading articles, Roman numerals) doesn't count against
//!   a match. A file that adds a subtitle to the provider's title ("Belle -
//!   The Dragon and the Freckled Princess" for "Belle") scores
//!   [`MAIN_TITLE`], so an exact title among the results still wins. The
//!   other way round only in the year the file names: "The Lion King 2
//!   (1998)" is "The Lion King II: Simba's Pride", but "Hamilton" isn't
//!   "Hamilton: History Has Its Eyes On You". Anything else scores the Dice
//!   coefficient of the two word sets, a word that differs by a plural `s`
//!   ("Meets" for "Meet") counting half.
//! - **Year**: a different release year scales the score down, one year
//!   off (a festival premiere, a regional release) only slightly.
//! - **Prominence**: among results that match at least as well, one with
//!   fewer votes loses up to [`PROMINENCE`], so a feature film beats the
//!   short or student film sharing its title and year, while remakes
//!   within ten times each other's votes stay close enough for a person to
//!   pick.
//!
//! A provider that finds nothing for a title tries the [`search_attempts`]
//! in turn, and one whose best result falls short of [`CONFIDENT`] can
//! score its top results again with the other names it knows them by.

/// The host's auto-match bar (`AUTO_MATCH_THRESHOLD`): below it, a
/// provider may look further, as with a result's alternative titles.
pub const CONFIDENT: f32 = 0.85;

/// Similarity of a title with a subtitle to its main title alone.
pub const MAIN_TITLE: f32 = 0.9;

/// What a result loses to an equal match with ten times its votes: past
/// the host's 0.05 margin, so the far better-known one is matched.
pub const PROMINENCE: f32 = 0.06;

/// One search result, in the provider's ranking order.
#[derive(Debug, Clone, Default)]
pub struct Candidate<'a> {
    /// The title the provider shows.
    pub title: &'a str,
    /// Every other name it goes by: original title, aliases, translations.
    pub aliases: Vec<&'a str>,
    /// Release year, or first-air year for a series.
    pub year: Option<i32>,
    /// How many people rated it with the provider, a measure of how widely
    /// it's seen that, unlike a trending score, doesn't fade. Without it,
    /// the provider's ranking stands in.
    pub votes: Option<u64>,
}

/// Each candidate's confidence in `[0, 1]` that it's the work titled
/// `query` and released in `query_year`, in the order given.
pub fn confidences(query: &str, query_year: Option<i32>, candidates: &[Candidate<'_>]) -> Vec<f32> {
    let query = Title::new(query);
    let base: Vec<f32> = candidates
        .iter()
        .map(|c| {
            let (title, named_year) = disambiguated(c.title);
            let year = named_year.or(c.year);
            // A subtitle the file leaves out names another work as often as
            // not, so only a year that agrees says this is the one.
            let same_year = query_year.is_some() && query_year == year;
            let similarity = |name: &str| {
                let s = query.similarity(name);
                if same_year && query.heads(name) {
                    s.max(MAIN_TITLE)
                } else {
                    s
                }
            };
            let similarity = c
                .aliases
                .iter()
                .map(|name| similarity(disambiguated(name).0))
                .fold(similarity(title), f32::max);
            similarity * year_factor(query_year, year)
        })
        .collect();
    candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            // Only results matching at least as well count as rivals.
            let rivals = || (0..candidates.len()).filter(|&j| base[j] >= base[i] - 1e-4);
            let prominence = match c.votes {
                Some(own) => {
                    let most = rivals()
                        .filter_map(|j| candidates[j].votes)
                        .fold(own, u64::max);
                    let ratio = (most as f64 + 1.0) / (own as f64 + 1.0);
                    1.0 - PROMINENCE * ratio.log10().clamp(0.0, 1.0) as f32
                }
                None => {
                    let ahead = rivals().filter(|&j| j < i).count().min(5);
                    1.0 - 0.02 * ahead as f32
                }
            };
            (base[i] * prominence).clamp(0.0, 1.0)
        })
        .collect()
}

/// How much `title` reads as the work `query` names, in `[0, 1]`.
pub fn title_similarity(query: &str, title: &str) -> f32 {
    Title::new(query).similarity(title)
}

/// `title` before its subtitle (`Belle: …`, `Belle - …`), when it has one.
pub fn main_title(title: &str) -> Option<&str> {
    let at = [":", " - ", " – ", " — "]
        .iter()
        .filter_map(|sep| title.find(sep))
        .min()?;
    let head = title[..at].trim();
    (!normalize(head).is_empty()).then_some(head)
}

/// The searches to try in turn until one finds anything: as named, by the
/// main title (a subtitle the provider doesn't know finds nothing), then
/// both without the year (the provider may date it a year apart). Score
/// every one against the full title and year.
pub fn search_attempts(title: &str, year: Option<i32>) -> Vec<(&str, Option<i32>)> {
    let titles: Vec<&str> = std::iter::once(title).chain(main_title(title)).collect();
    let years = std::iter::once(year).chain(year.map(|_| None));
    years
        .flat_map(|y| titles.iter().map(move |&t| (t, y)))
        .collect()
}

/// `title` without a trailing disambiguator a provider adds to tell
/// namesakes apart, `(2013)` or `(US)`, and the year one names. A year
/// there is the provider's own pick, so it beats a first-air date that may
/// be a pilot's or a miniseries' ("Battlestar Galactica (2003)" first aired
/// in 2005 by its listing).
pub fn disambiguated(title: &str) -> (&str, Option<i32>) {
    let Some((base, inner)) = title
        .trim_end()
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once('('))
    else {
        return (title, None);
    };
    let base = base.trim_end();
    let year = (inner.len() == 4)
        .then(|| inner.parse::<i32>().ok())
        .flatten()
        .filter(|y| (1880..=2200).contains(y));
    let country = (2..=3).contains(&inner.len()) && inner.bytes().all(|b| b.is_ascii_uppercase());
    if base.is_empty() || (year.is_none() && !country) {
        return (title, None);
    }
    (base, year)
}

/// One episode in a provider's listing of a series, specials included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListedEpisode<'a> {
    pub season: u32,
    pub episode: u32,
    pub title: &'a str,
}

/// The episode a file numbered `season`/`episode` and titled `title` is,
/// with how sure that is, from the series' whole `listing`.
///
/// The number stands when the provider lists it and its title agrees (or
/// one holds the other, as a multi-part file's does), or when no other
/// episode's title clearly does: titles differ in translation
/// more often than files are misnumbered. Otherwise a title that matches one
/// episode confidently and leads every other names it, as when a file
/// follows another order ("Futurama" by production) or files a special as a
/// season's episode ("The Office - s03e01 - The Christmas Special Part 1"
/// for Season 0's "Christmas Special (1)"). `None` when the provider lists
/// neither.
pub fn episode_in<'a>(
    season: u32,
    episode: u32,
    title: &str,
    listing: &[ListedEpisode<'a>],
) -> Option<(ListedEpisode<'a>, f32)> {
    let numbered = listing
        .iter()
        .find(|e| e.season == season && e.episode == episode)
        .copied();
    let query = Title::new(title);
    if let Some(e) = numbered
        && (query.similarity(e.title) >= CONFIDENT || query.overlaps(e.title))
    {
        return Some((e, 1.0));
    }
    // A provider may lead titles with a label the file leaves out
    // ("Session #1: Asteroid Blues").
    let similarity = |e: &ListedEpisode<'_>| {
        let after_label = main_title(e.title)
            .map(|head| e.title[head.len()..].trim_start_matches([' ', ':', '-', '–', '—']));
        after_label
            .map_or(0.0, |t| query.similarity(t))
            .max(query.similarity(e.title))
    };
    let mut ranked: Vec<(f32, ListedEpisode<'a>)> =
        listing.iter().map(|e| (similarity(e), *e)).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let by_title = match ranked.as_slice() {
        [(best, e), rest @ ..]
            if *best >= CONFIDENT && rest.first().is_none_or(|(next, _)| best - next >= 0.05) =>
        {
            Some((*e, *best))
        }
        _ => None,
    };
    by_title.or(numbered.map(|e| (e, 1.0)))
}

fn year_factor(query: Option<i32>, result: Option<i32>) -> f32 {
    match (query, result) {
        (Some(q), Some(y)) if q == y => 1.0,
        (Some(q), Some(y)) if (q - y).abs() == 1 => 0.9,
        (Some(_), Some(_)) => 0.5,
        (Some(_), None) => 0.8,
        (None, _) => 0.95,
    }
}

/// A query title normalized once, with its main title, for comparing
/// against many results.
struct Title {
    words: Vec<String>,
    main: Option<Vec<String>>,
}

impl Title {
    fn new(query: &str) -> Self {
        Self {
            words: normalize(query),
            main: main_title(query).map(normalize),
        }
    }

    /// Whether either title's words all appear in the other's, as a
    /// multi-part file's "Sozin's Comet" does in its first part's
    /// "Sozin's Comet (1): The Phoenix King".
    fn overlaps(&self, title: &str) -> bool {
        let (a, b) = (&self.words, &normalize(title));
        let within =
            |x: &Vec<String>, y: &Vec<String>| !x.is_empty() && x.iter().all(|w| y.contains(w));
        within(a, b) || within(b, a)
    }

    /// Whether `title` is this one with a subtitle added.
    fn heads(&self, title: &str) -> bool {
        main_title(title).is_some_and(|head| normalize(head) == self.words)
    }

    fn similarity(&self, title: &str) -> f32 {
        let (a, b) = (&self.words, &normalize(title));
        if a.is_empty() || b.is_empty() {
            return 0.0;
        }
        if a == b {
            return 1.0;
        }
        if self.main.as_ref() == Some(b) {
            return MAIN_TITLE;
        }
        // A plural `s` counts half a word, costing a long title less than a
        // short one: "Aliens" is still not "Alien".
        let plural =
            |w: &str, v: &str| w.strip_suffix('s') == Some(v) || v.strip_suffix('s') == Some(w);
        let shared: f32 = a
            .iter()
            .map(|w| {
                if b.contains(w) {
                    1.0
                } else if b.iter().any(|v| plural(w, v)) {
                    0.5
                } else {
                    0.0
                }
            })
            .sum();
        2.0 * shared / (a.len() + b.len()) as f32
    }
}

/// A title as the words that tell it apart: lowercased and unaccented,
/// `&` read as "and", apostrophes joined ("Ocean's" is "oceans"), other
/// punctuation a word break, Roman numerals I–X as digits ("Part I" is
/// "Part 1"; read the same way on both sides, "I, Robot" still matches), and "the",
/// "a", "an" and "part" dropped ("Christmas Special Part 1" is a provider's
/// "Christmas Special (1)").
pub fn normalize(title: &str) -> Vec<String> {
    let mut spelled = String::with_capacity(title.len());
    for c in title.chars().flat_map(char::to_lowercase) {
        match c {
            '&' => spelled.push_str(" and "),
            '\'' | '’' | 'ʼ' | '`' => {}
            c => match fold(c) {
                Some(plain) => spelled.push_str(plain),
                None if c.is_alphanumeric() => spelled.push(c),
                None => spelled.push(' '),
            },
        }
    }
    spelled
        .split_whitespace()
        .filter(|w| !matches!(*w, "the" | "a" | "an" | "part"))
        .map(|w| {
            let numeral = match w {
                "i" => "1",
                "ii" => "2",
                "iii" => "3",
                "iv" => "4",
                "v" => "5",
                "vi" => "6",
                "vii" => "7",
                "viii" => "8",
                "ix" => "9",
                "x" => "10",
                w => w,
            };
            numeral.to_string()
        })
        .collect()
}

/// The plain spelling of an accented Latin letter or a superscript digit.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'þ' => "th",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        // "Alien³" is "Alien 3".
        '¹' => " 1",
        '²' => " 2",
        '³' => " 3",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie<'a>(title: &'a str, year: i32, votes: u64) -> Candidate<'a> {
        Candidate {
            title,
            year: Some(year),
            votes: Some(votes),
            ..Candidate::default()
        }
    }

    /// The host's rule: clears the bar and leads the runner-up by 0.05.
    fn auto_match(scores: &[f32]) -> Option<usize> {
        let mut order: Vec<usize> = (0..scores.len()).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        let best = *order.first()?;
        let clear = scores[best] >= CONFIDENT;
        let leads = order
            .get(1)
            .is_none_or(|&r| scores[best] - scores[r] >= 0.05);
        (clear && leads).then_some(best)
    }

    #[test]
    fn spelling_filenames_cannot_carry_still_matches() {
        for (file, title) in [
            ("Deadpool and Wolverine", "Deadpool & Wolverine"),
            ("Tom and Jerry", "Tom & Jerry"),
            (
                "Mission Impossible - Fallout",
                "Mission: Impossible - Fallout",
            ),
            ("Les Miserables", "Les Misérables"),
            ("Pokemon - Detective Pikachu", "Pokémon Detective Pikachu"),
            ("Oceans Eleven", "Ocean's Eleven"),
            ("Schindlers List", "Schindler’s List"),
            ("Rocky 2", "Rocky II"),
            ("Breaking Dawn Part I", "Breaking Dawn - Part 1"),
            ("Alien 3", "Alien³"),
            ("Matrix", "The Matrix"),
            ("WALL-E", "WALL·E"),
        ] {
            assert_eq!(title_similarity(file, title), 1.0, "{file} / {title}");
        }
    }

    #[test]
    fn a_title_against_its_own_main_title_is_close_but_not_exact() {
        for (file, title) in [
            ("Belle - The Dragon and the Freckled Princess", "Belle"),
            ("Belle: The Dragon and the Freckled Princess", "Belle"),
            ("F1 - The Movie", "F1"),
        ] {
            assert_eq!(
                title_similarity(file, title),
                MAIN_TITLE,
                "{file} / {title}"
            );
        }
        // A subtitle the file lacks names another work as often as not.
        assert!(title_similarity("Hamilton", "Hamilton: History Has Its Eyes On You") < 0.85);
        assert!(title_similarity("Dune", "Dune: Part Two") < 0.85);
        // Two films sharing a main title are no closer for it.
        assert!(
            title_similarity("Star Wars - The Last Jedi", "Star Wars: The Force Awakens") < 0.85
        );
        // Hyphenated words aren't subtitles.
        assert_eq!(main_title("Spider-Man"), None);
        assert_eq!(main_title(": Nothing before"), None);
    }

    #[test]
    fn an_exact_title_beats_the_film_its_main_title_names() {
        let results = [
            movie("Alien", 1979, 17263),
            movie("Alien: Romulus", 2024, 3000),
        ];
        let scores = confidences("Alien - Romulus", None, &results);
        assert_eq!(auto_match(&scores), Some(1));
    }

    #[test]
    fn a_subtitle_the_file_leaves_out_matches_in_the_year_it_names() {
        // TVDB's listing, whose aliases carry the subtitle too.
        let pride = [Candidate {
            title: "The Lion King II: Simba's Pride",
            aliases: vec!["Król Lew II", "The Lion King 2: Simba's Pride"],
            year: Some(1998),
            votes: None,
        }];
        assert_eq!(
            auto_match(&confidences("The Lion King 2", Some(1998), &pride)),
            Some(0)
        );
        assert_eq!(
            auto_match(&confidences("The Lion King 2", Some(1999), &pride)),
            None
        );
        assert_eq!(
            auto_match(&confidences("The Lion King 2", None, &pride)),
            None
        );
        // The work the file names exactly still wins, however well known
        // the other.
        let results = [
            movie("Hamilton: History Has Its Eyes On You", 2020, 5000),
            movie("Hamilton", 2020, 50),
        ];
        assert_eq!(
            auto_match(&confidences("Hamilton", Some(2020), &results)),
            Some(1)
        );
    }

    #[test]
    fn a_plural_s_costs_half_a_word() {
        // TVDB's title; TMDb finds nothing for the file's.
        let sherlock = [Candidate {
            title: "Tom and Jerry Meet Sherlock Holmes",
            year: Some(2010),
            ..Candidate::default()
        }];
        let query = "Tom and Jerry Meets Sherlock Holmes";
        assert_eq!(
            auto_match(&confidences(query, Some(2010), &sherlock)),
            Some(0)
        );
        // In a short title it's another work.
        let results = [movie("Alien", 1979, 17263), movie("Aliens", 1986, 10000)];
        assert_eq!(auto_match(&confidences("Aliens", None, &results)), Some(1));
        assert!(title_similarity("Alien", "Aliens") < CONFIDENT);
    }

    #[test]
    fn the_film_people_saw_wins_a_tie_with_obscure_namesakes() {
        let results = [
            movie("Obsession", 2026, 6909),
            movie("Obsession", 2026, 0),
            movie("Odd Obsession", 1959, 30),
            movie("Obsession", 2026, 0),
        ];
        assert_eq!(
            auto_match(&confidences("Obsession", Some(2026), &results)),
            Some(0)
        );
        // A tenth of the votes is enough to tell them apart.
        let results = [
            movie("Above Suspicion", 2019, 328),
            movie("Above Suspicion", 2019, 25),
        ];
        let scores = confidences("Above Suspicion", Some(2019), &results);
        assert_eq!(auto_match(&scores), Some(0));
    }

    #[test]
    fn remakes_of_similar_standing_stay_ambiguous_without_a_year() {
        let results = [movie("Dune", 2021, 16154), movie("Dune", 1984, 3663)];
        assert_eq!(auto_match(&confidences("Dune", None, &results)), None);
        assert_eq!(
            auto_match(&confidences("Dune", Some(1984), &results)),
            Some(1)
        );
    }

    #[test]
    fn a_better_known_weaker_match_does_not_hold_back_an_exact_one() {
        let results = [
            movie("The Thing Called Love", 1993, 90000),
            movie("The Thing", 1982, 20),
        ];
        let scores = confidences("The Thing", Some(1982), &results);
        assert_eq!(scores[1], 1.0);
        assert_eq!(auto_match(&scores), Some(1));
    }

    #[test]
    fn the_misses_that_prompted_this() {
        let deadpool = [movie("Deadpool & Wolverine", 2024, 8000)];
        let belle = [Candidate {
            aliases: vec!["竜とそばかすの姫"],
            ..movie("Belle", 2021, 900)
        }];
        let belle_query = "Belle - The Dragon and the Freckled Princess";
        assert_eq!(
            auto_match(&confidences(
                "Deadpool and Wolverine",
                Some(2024),
                &deadpool
            )),
            Some(0)
        );
        assert_eq!(
            auto_match(&confidences(belle_query, Some(2021), &belle)),
            Some(0)
        );
        // Without a year, the 2013 "Belle" is as good a guess.
        let both = [movie("Belle", 2021, 900), movie("Belle", 2013, 600)];
        assert_eq!(auto_match(&confidences(belle_query, None, &both)), None);
    }

    #[test]
    fn without_votes_only_better_ranked_equal_matches_count() {
        let unranked = |title| Candidate {
            title,
            ..Candidate::default()
        };
        let results = [
            unranked("Obsessed"),
            unranked("Obsession Island"),
            unranked("Obsession"),
            unranked("Obsession"),
        ];
        let scores = confidences("Obsession", None, &results);
        assert_eq!(scores[2], 0.95);
        assert!(scores[3] < scores[2]);
    }

    #[test]
    fn a_providers_disambiguator_is_no_part_of_the_title() {
        assert_eq!(
            disambiguated("The Americans (2013)"),
            ("The Americans", Some(2013))
        );
        assert_eq!(disambiguated("The Office (US)"), ("The Office", None));
        assert_eq!(disambiguated("Love (Actually)"), ("Love (Actually)", None));
        assert_eq!(disambiguated("(2013)"), ("(2013)", None));

        let listed = |title, year| Candidate {
            title,
            year: Some(year),
            ..Candidate::default()
        };
        let results = [
            listed("Battlestar Galactica", 1978),
            listed("Battlestar Galactica (2003)", 2005),
        ];
        let scores = confidences("Battlestar Galactica", Some(2003), &results);
        assert_eq!(auto_match(&scores), Some(1));
        let results = [
            listed("House of Cards", 1990),
            listed("House of Cards (US)", 2013),
        ];
        let scores = confidences("House of Cards", Some(2013), &results);
        assert_eq!(auto_match(&scores), Some(1));
    }

    #[test]
    fn an_episode_is_found_by_number_then_by_title() {
        let ep = |season, episode, title| ListedEpisode {
            season,
            episode,
            title,
        };
        let office = [
            ep(0, 1, "Christmas Special (1)"),
            ep(0, 2, "Christmas Special (2)"),
            ep(1, 1, "Downsize"),
            ep(2, 1, "Merger"),
        ];
        let found = |s, e, t, listing: &[ListedEpisode<'static>]| {
            episode_in(s, e, t, listing).map(|(e, _)| (e.season, e.episode))
        };
        // Filed as a season's episodes, listed as specials.
        assert_eq!(
            found(3, 1, "The Christmas Special Part 1", &office),
            Some((0, 1))
        );
        assert_eq!(
            found(3, 2, "The Christmas Special Part 2 + C", &office),
            Some((0, 2))
        );
        // The number stands when the title agrees or settles nothing.
        assert_eq!(found(1, 1, "Downsize", &office), Some((1, 1)));
        assert_eq!(found(1, 1, "Episode 1", &office), Some((1, 1)));
        assert_eq!(
            found(1, 1, "Downsizing (Translated)", &office),
            Some((1, 1))
        );
        assert_eq!(found(3, 9, "Episode 9", &office), None);

        // A merged two-parter shifts the provider's numbers; the title
        // finds the episode the file is.
        let merged = [
            ep(4, 1, "Fun Run"),
            ep(4, 2, "Dunder Mifflin Infinity"),
            ep(4, 3, "Launch Party"),
        ];
        assert_eq!(
            found(4, 3, "Dunder Mifflin Infinity", &merged),
            Some((4, 2))
        );
        // A label the provider leads its titles with is no part of them.
        let bebop = [
            ep(1, 1, "Session #2: Stray Dog Strut"),
            ep(1, 2, "Session #3: Honky Tonk Women"),
            ep(0, 1, "Session #1: Asteroid Blues"),
        ];
        assert_eq!(found(1, 1, "Asteroid Blues", &bebop), Some((0, 1)));
        assert_eq!(found(1, 2, "Stray Dog Strut", &bebop), Some((1, 1)));
        // A multi-part file keeps its number though a special matches better.
        let avatar = [
            ep(0, 30, "Sozin's Comet"),
            ep(3, 18, "Sozin's Comet (1): The Phoenix King"),
        ];
        assert_eq!(found(3, 18, "Sozin's Comet", &avatar), Some((3, 18)));
        // Two titles matching as well settle nothing.
        let twins = [ep(4, 1, "Fun Run (1)"), ep(4, 2, "Fun Run (2)")];
        assert_eq!(found(4, 1, "Fun Run", &twins), Some((4, 1)));
    }

    #[test]
    fn other_names_match() {
        let results = [Candidate {
            aliases: vec!["Harry Potter and the Sorcerer's Stone"],
            ..movie("Harry Potter and the Philosopher's Stone", 2001, 30000)
        }];
        let scores = confidences("Harry Potter and the Sorcerers Stone", Some(2001), &results);
        assert_eq!(scores, [1.0]);
    }

    #[test]
    fn searches_fall_back_to_the_main_title_then_any_year() {
        assert_eq!(
            search_attempts("Belle - The Dragon", Some(2021)),
            [
                ("Belle - The Dragon", Some(2021)),
                ("Belle", Some(2021)),
                ("Belle - The Dragon", None),
                ("Belle", None),
            ]
        );
        assert_eq!(search_attempts("Dune", None), [("Dune", None)]);
    }
}
