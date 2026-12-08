// SPDX-License-Identifier: AGPL-3.0-only
//
// Matching and cleanup every book plugin needs: the host's search hints,
// ISBNs, contributor roles, series positions, languages, loose dates, HTML
// descriptions and match confidence. Each plugin builds from its own
// directory alone, so the book plugins carry identical copies of this file
// rather than share a crate; keep them identical.

// Each plugin uses part of this file.
#![allow(dead_code)]

/// What the host's scanner knows about a book or a recording, from its
/// `search-query.hints`. Unknown hints are ignored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hints {
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    /// ISBN-13, checksum valid.
    pub isbn: Option<String>,
    /// Uppercase.
    pub asin: Option<String>,
    /// ISO 639-1.
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub series: Option<String>,
    pub series_position: Option<String>,
    /// A recording's runtime.
    pub duration_ms: Option<i64>,
    /// A Project Gutenberg ebook number.
    pub gutenberg: Option<u64>,
    /// Every other id the book carries, as `(namespace, value)`: another
    /// provider's, which a plugin that knows that namespace can look up.
    pub ids: Vec<(String, String)>,
}

impl Hints {
    /// The values of the ids in `namespace`, in the order the host sent them.
    pub fn ids_in<'a>(&'a self, namespace: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.ids
            .iter()
            .filter(move |(ns, _)| ns == namespace)
            .map(|(_, value)| value.as_str())
    }
}

impl Hints {
    pub fn parse(hints: &[String]) -> Self {
        let mut out = Self::default();
        for hint in hints {
            let Some((key, value)) = hint.split_once(':') else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "author" => out.authors.push(value.to_string()),
                "narrator" => out.narrators.push(value.to_string()),
                "isbn" => out.isbn = out.isbn.or_else(|| isbn13(value)),
                "asin" => {
                    let asin = value.to_ascii_uppercase();
                    if asin.len() == 10 && asin.bytes().all(|b| b.is_ascii_alphanumeric()) {
                        out.asin.get_or_insert(asin);
                    }
                }
                "language" => out.language = out.language.or_else(|| iso639_1(value)),
                "publisher" => out.publisher = Some(value.to_string()),
                "series" => out.series = Some(value.to_string()),
                "series-position" => out.series_position = series_position(value),
                "duration-ms" => out.duration_ms = value.parse().ok().filter(|ms| *ms > 0),
                "gutenberg" => out.gutenberg = value.parse().ok().filter(|n| *n > 0),
                // Search context the host sends other kinds, never an id.
                "season" | "episode" | "parent-external-id" => {}
                namespace => {
                    let id = (namespace.to_string(), value.to_string());
                    if is_namespace(namespace) && !out.ids.contains(&id) {
                        out.ids.push(id);
                    }
                }
            }
        }
        out
    }
}

/// An external-id namespace as the host writes them: lowercase ASCII
/// letters, digits and inner hyphens.
fn is_namespace(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `raw` as an ISBN-13 (digits only), converting an ISBN-10; `None` unless
/// the check digit is right.
pub fn isbn13(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\u{2010}' | '\u{2011}'))
        .collect();
    let cleaned = cleaned.to_ascii_uppercase();
    match cleaned.len() {
        13 if cleaned.bytes().all(|b| b.is_ascii_digit()) => {
            let digits: Vec<u32> = cleaned.bytes().map(|b| u32::from(b - b'0')).collect();
            (isbn13_check(&digits[..12]) == digits[12]).then_some(cleaned)
        }
        10 => {
            let bytes = cleaned.as_bytes();
            if !bytes[..9].iter().all(u8::is_ascii_digit) {
                return None;
            }
            let check = match bytes[9] {
                b'X' => 10,
                b if b.is_ascii_digit() => u32::from(b - b'0'),
                _ => return None,
            };
            let digits: Vec<u32> = bytes[..9].iter().map(|b| u32::from(b - b'0')).collect();
            let sum: u32 = digits
                .iter()
                .enumerate()
                .map(|(i, d)| d * (10 - i as u32))
                .sum::<u32>()
                + check;
            if !sum.is_multiple_of(11) {
                return None;
            }
            let mut out: Vec<u32> = vec![9, 7, 8];
            out.extend_from_slice(&digits);
            let last = isbn13_check(&out);
            out.push(last);
            Some(out.iter().map(|d| char::from(b'0' + *d as u8)).collect())
        }
        _ => None,
    }
}

fn isbn13_check(first12: &[u32]) -> u32 {
    let sum: u32 = first12
        .iter()
        .enumerate()
        .map(|(i, d)| if i % 2 == 0 { *d } else { d * 3 })
        .sum();
    (10 - sum % 10) % 10
}

/// The book role a provider's free-text credit names, or `None` for credits
/// the host doesn't show (forewords, cover art, ...).
pub fn normalize_role(raw: &str) -> Option<&'static str> {
    let role = raw.trim().to_lowercase();
    let has = |needle: &str| role.contains(needle);
    if has("narrat") || has("read by") || role == "reader" || has("performer") {
        Some("Narrator")
    } else if has("translat") || role == "trl" {
        Some("Translator")
    } else if has("illustr") || role == "ill" {
        Some("Illustrator")
    } else if has("editor") || has("edited") || role == "edt" || role == "ed." {
        Some("Editor")
    } else if role.is_empty() || has("author") || has("writer") || role == "aut" || role == "by" {
        Some("Author")
    } else {
        None
    }
}

/// A series position as the host stores it: "Book 1" is "1", "2.50" is
/// "2.5", "Book Three" is "3"; ranges ("1-3") stay ranges.
pub fn series_position(raw: &str) -> Option<String> {
    const WORDS: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    let lower = raw.trim().to_lowercase();
    // Each number with the character after it, to tell a range ("1-3").
    let mut numbers = Vec::new();
    let mut current = String::new();
    for c in lower.chars() {
        if c.is_ascii_digit() || (c == '.' && !current.is_empty() && !current.contains('.')) {
            current.push(c);
        } else if !current.is_empty() {
            numbers.push((std::mem::take(&mut current), c));
        }
    }
    if !current.is_empty() {
        numbers.push((current, ' '));
    }
    if let Some((first, sep)) = numbers.first() {
        let first = trim_number(first);
        if let (Some((second, _)), '-') = (numbers.get(1), *sep) {
            return Some(format!("{first}-{}", trim_number(second)));
        }
        return Some(first);
    }
    lower
        .split(|c: char| !c.is_alphanumeric())
        .find_map(|word| WORDS.iter().position(|w| *w == word))
        .map(|i| (i + 1).to_string())
}

fn trim_number(raw: &str) -> String {
    let raw = raw.trim_end_matches('.');
    if let Some((whole, frac)) = raw.split_once('.') {
        let frac = frac.trim_end_matches('0');
        let whole = whole.trim_start_matches('0');
        let whole = if whole.is_empty() { "0" } else { whole };
        if frac.is_empty() {
            whole.to_string()
        } else {
            format!("{whole}.{frac}")
        }
    } else {
        let trimmed = raw.trim_start_matches('0');
        if trimmed.is_empty() { "0" } else { trimmed }.to_string()
    }
}

/// A float position ("1.0", "2.5") as text.
pub fn position_from_f64(value: f64) -> Option<String> {
    (value.is_finite() && value >= 0.0).then(|| trim_number(&format!("{value}")))
}

/// ISO 639-1 for a 639-1 or 639-2 (B or T) code or an English language
/// name; `None` for languages outside this table.
pub fn iso639_1(raw: &str) -> Option<String> {
    const TABLE: &[(&str, &str, &str, &str)] = &[
        // (639-1, 639-2/B, 639-2/T, English name)
        ("en", "eng", "eng", "english"),
        ("de", "ger", "deu", "german"),
        ("fr", "fre", "fra", "french"),
        ("es", "spa", "spa", "spanish"),
        ("it", "ita", "ita", "italian"),
        ("pt", "por", "por", "portuguese"),
        ("nl", "dut", "nld", "dutch"),
        ("sv", "swe", "swe", "swedish"),
        ("da", "dan", "dan", "danish"),
        ("no", "nor", "nor", "norwegian"),
        ("nb", "nob", "nob", "norwegian bokmal"),
        ("fi", "fin", "fin", "finnish"),
        ("is", "ice", "isl", "icelandic"),
        ("pl", "pol", "pol", "polish"),
        ("cs", "cze", "ces", "czech"),
        ("sk", "slo", "slk", "slovak"),
        ("hu", "hun", "hun", "hungarian"),
        ("ro", "rum", "ron", "romanian"),
        ("bg", "bul", "bul", "bulgarian"),
        ("el", "gre", "ell", "greek"),
        ("ru", "rus", "rus", "russian"),
        ("uk", "ukr", "ukr", "ukrainian"),
        ("sr", "srp", "srp", "serbian"),
        ("hr", "hrv", "hrv", "croatian"),
        ("sl", "slv", "slv", "slovenian"),
        ("lt", "lit", "lit", "lithuanian"),
        ("lv", "lav", "lav", "latvian"),
        ("et", "est", "est", "estonian"),
        ("tr", "tur", "tur", "turkish"),
        ("he", "heb", "heb", "hebrew"),
        ("ar", "ara", "ara", "arabic"),
        ("fa", "per", "fas", "persian"),
        ("hi", "hin", "hin", "hindi"),
        ("bn", "ben", "ben", "bengali"),
        ("ta", "tam", "tam", "tamil"),
        ("ur", "urd", "urd", "urdu"),
        ("zh", "chi", "zho", "chinese"),
        ("ja", "jpn", "jpn", "japanese"),
        ("ko", "kor", "kor", "korean"),
        ("vi", "vie", "vie", "vietnamese"),
        ("th", "tha", "tha", "thai"),
        ("id", "ind", "ind", "indonesian"),
        ("ms", "may", "msa", "malay"),
        ("tl", "tgl", "tgl", "tagalog"),
        ("ca", "cat", "cat", "catalan"),
        ("eu", "baq", "eus", "basque"),
        ("gl", "glg", "glg", "galician"),
        ("ga", "gle", "gle", "irish"),
        ("cy", "wel", "cym", "welsh"),
        ("la", "lat", "lat", "latin"),
        ("eo", "epo", "epo", "esperanto"),
        ("af", "afr", "afr", "afrikaans"),
        ("sw", "swa", "swa", "swahili"),
    ];
    let key = raw.trim().to_lowercase();
    // "en-US", "pt_BR"
    let key = key.split(['-', '_']).next().unwrap_or_default();
    TABLE
        .iter()
        .find(|(one, b, t, name)| key == *one || key == *b || key == *t || key == *name)
        .map(|(one, ..)| (*one).to_string())
}

/// An ISO 8601 date, as precise as `raw` is ("2021-05-04", "1991-12",
/// "1968"), from the loose forms catalogs write: ISO dates, "May 4, 2021",
/// "4 May 2021", "May 2021", a bare year, or a year anywhere in the text.
pub fn loose_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let iso: Vec<&str> = raw.get(..10).unwrap_or(raw).split('-').collect();
    if let [y, rest @ ..] = iso.as_slice()
        && y.len() == 4
        && y.bytes().all(|b| b.is_ascii_digit())
        && rest.len() <= 2
        && rest
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
        && (raw.len() == 4 || raw.as_bytes().get(4) == Some(&b'-'))
    {
        return Some(raw.get(..(4 + rest.len() * 3)).unwrap_or(raw).to_string());
    }
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let words: Vec<String> = raw
        .split(|c: char| c.is_whitespace() || c == ',' || c == '.' || c == '/')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let year = words
        .iter()
        .find(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|w| w.parse::<u32>().ok())
        .filter(|y| (1000..=2999).contains(y))?;
    let month = words.iter().find_map(|w| {
        MONTHS
            .iter()
            .position(|m| w.len() >= 3 && w.starts_with(m))
            .map(|i| i + 1)
    });
    let day = words
        .iter()
        .find(|w| (1..=2).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|w| w.parse::<u32>().ok())
        .filter(|d| (1..=31).contains(d));
    Some(match (month, day) {
        (Some(m), Some(d)) => format!("{year:04}-{m:02}-{d:02}"),
        (Some(m), None) => format!("{year:04}-{m:02}"),
        _ => format!("{year:04}"),
    })
}

/// The year of an ISO 8601 date.
pub fn year_of(date: &str) -> Option<i32> {
    date.get(..4)?.parse().ok()
}

/// Plain text from a catalog's HTML description, paragraphs kept as blank
/// lines.
pub fn strip_html(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start..];
            break;
        };
        let tag = rest[start + 1..start + end].trim().to_ascii_lowercase();
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default();
        match name {
            "p" | "div" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" => {
                text.push_str("\n\n");
            }
            "br" | "li" | "tr" => text.push('\n'),
            _ => {}
        }
        rest = &rest[start + end + 1..];
    }
    text.push_str(rest);
    let text = decode_entities(&text);
    let mut paragraphs = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join("\n"));
    }
    paragraphs.join("\n\n")
}

/// `text` with HTML's character references decoded.
pub fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';').filter(|i| *i <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('\u{2013}'),
            "mdash" => Some('\u{2014}'),
            "hellip" => Some('\u{2026}'),
            "rsquo" => Some('\u{2019}'),
            "lsquo" => Some('\u{2018}'),
            "rdquo" => Some('\u{201d}'),
            "ldquo" => Some('\u{201c}'),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `s` lowercased to letters and digits, words single-spaced, common Latin
/// accents folded, bracketed qualifiers ("(Unabridged)", "[Spanish
/// Edition]") and a leading article dropped.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '&' => out.push_str(" and "),
            _ => {
                for lower in c.to_lowercase() {
                    let folded = fold_accent(lower);
                    if folded.is_alphanumeric() {
                        out.push(folded);
                    } else if lower == '\'' || lower == '\u{2019}' {
                        // "Hitchhiker's" and "Hitchhikers" are one word.
                    } else {
                        out.push(' ');
                    }
                }
            }
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    let words = match words.as_slice() {
        [first, rest @ ..] if !rest.is_empty() && matches!(*first, "the" | "a" | "an") => rest,
        all => all,
    };
    words.join(" ")
}

fn fold_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'ç' | 'č' | 'ć' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'š' | 'ś' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        'ř' => 'r',
        'ł' => 'l',
        'đ' | 'ď' => 'd',
        'ť' => 't',
        'ß' => 's',
        other => other,
    }
}

fn levenshtein_ratio(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    1.0 - previous[b.len()] as f32 / longest as f32
}

/// How alike two titles are, 0 to 1. A title matching the other's main
/// title (before a colon or a subtitle) scores nearly as well as an exact
/// match, since catalogs disagree on whether the subtitle belongs.
pub fn title_similarity(a: &str, b: &str) -> f32 {
    let (fa, fb) = (fold(a), fold(b));
    if fa.is_empty() || fb.is_empty() {
        return 0.0;
    }
    if fa == fb {
        return 1.0;
    }
    let main = |s: &str| fold(s.split([':', ';']).next().unwrap_or(s));
    let (ma, mb) = (main(a), main(b));
    let mut best = levenshtein_ratio(&fa, &fb);
    if !ma.is_empty() && (ma == fb || mb == fa || ma == mb) {
        best = best.max(0.92);
    }
    best.max(levenshtein_ratio(&ma, &mb) * 0.9)
}

/// `name` as "First Last", from a catalog's "Last, First".
pub fn natural_name(name: &str) -> String {
    let name = name.trim();
    // "Wells, H. G. (Herbert George)"
    let name = match name.find(" (") {
        Some(i) if name.ends_with(')') => &name[..i],
        _ => name,
    };
    match name.split_once(", ") {
        Some((last, first))
            if !first.contains(',')
                && !matches!(
                    first.trim_end_matches('.').to_lowercase().as_str(),
                    "jr" | "sr" | "ii" | "iii" | "iv"
                ) =>
        {
            format!("{} {}", first.trim(), last.trim())
        }
        _ => name.to_string(),
    }
}

/// How alike two people's names are, 0 to 1: the same surname and
/// compatible given names ("J. R. R. Tolkien", "John Ronald Reuel
/// Tolkien") score high.
pub fn name_similarity(a: &str, b: &str) -> f32 {
    let (fa, fb) = (fold(&natural_name(a)), fold(&natural_name(b)));
    if fa.is_empty() || fb.is_empty() {
        return 0.0;
    }
    if fa == fb || fa.replace(' ', "") == fb.replace(' ', "") {
        return 1.0;
    }
    let ta: Vec<&str> = fa.split(' ').collect();
    let tb: Vec<&str> = fb.split(' ').collect();
    let (Some(last_a), Some(last_b)) = (ta.last(), tb.last()) else {
        return 0.0;
    };
    if last_a == last_b {
        let first_a = ta.first().and_then(|w| w.chars().next());
        let first_b = tb.first().and_then(|w| w.chars().next());
        if ta.len() == 1 || tb.len() == 1 || first_a == first_b {
            return 0.9;
        }
        return 0.6;
    }
    levenshtein_ratio(&fa, &fb) * 0.9
}

/// The best match of any wanted name among `found`, or `None` when nothing
/// was wanted.
pub fn names_match(wanted: &[String], found: &[String]) -> Option<f32> {
    if wanted.is_empty() {
        return None;
    }
    Some(
        wanted
            .iter()
            .flat_map(|w| found.iter().map(move |f| name_similarity(w, f)))
            .fold(0.0, f32::max),
    )
}

/// Below this, a candidate's authors aren't the wanted ones.
pub const AUTHOR_MATCH: f32 = 0.75;
/// Below this, a candidate's title isn't the wanted one.
pub const TITLE_MATCH: f32 = 0.7;
/// The most a match without a matching author scores, so the host flags it
/// for review rather than applying it.
pub const UNCONFIRMED_CAP: f32 = 0.55;

/// What a candidate looks like next to the query.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Evidence {
    pub title: f32,
    /// `None` when the query named no author.
    pub author: Option<f32>,
    /// `None` when the query named none, or the candidate has none.
    pub narrator: Option<f32>,
    /// `None` when either side's language is unknown.
    pub language_matches: Option<bool>,
    /// The candidate's runtime less the query's, when both are known.
    pub runtime_delta_ms: Option<i64>,
}

impl Evidence {
    /// Confidence in [0, 1]. With a runtime to compare (a recording), the
    /// runtime weighs most, then title, then author; otherwise title and
    /// author. A candidate without a matching author or title never scores
    /// above [`UNCONFIRMED_CAP`].
    pub fn confidence(&self) -> f32 {
        let author = self.author.unwrap_or(0.0);
        let mut score = match self.runtime_delta_ms {
            Some(delta) => 0.7 * runtime_closeness(delta) + 0.2 * self.title + 0.1 * author,
            None => match self.narrator {
                Some(narrator) => 0.6 * self.title + 0.3 * author + 0.1 * narrator,
                None => 0.65 * self.title + 0.35 * author,
            },
        };
        if self.language_matches == Some(false) {
            score -= 0.15;
        }
        if author < AUTHOR_MATCH {
            score = score.min(UNCONFIRMED_CAP);
        }
        // A different title is never rescued by its author or runtime.
        if self.title < TITLE_MATCH {
            score = score.min(UNCONFIRMED_CAP.min(self.title));
        }
        score.clamp(0.0, 1.0)
    }
}

/// How well a recording's runtime matches, 0 to 1: full marks within a
/// minute, 0.6 at five minutes off, nothing past ten (Audiobookshelf's
/// curve).
pub fn runtime_closeness(delta_ms: i64) -> f32 {
    let secs = (delta_ms.unsigned_abs() as f32) / 1000.0;
    if secs <= 60.0 {
        1.0
    } else if secs <= 300.0 {
        1.0 - 0.4 * (secs - 60.0) / 240.0
    } else if secs <= 600.0 {
        0.6 * (600.0 - secs) / 300.0
    } else {
        0.0
    }
}

/// `input` percent-encoded for a URL query value.
pub fn percent_encode(input: &str) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            output.push(char::from(byte));
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}

/// Where a redirect from `from` to `location` leads, when that's an https
/// URL on one of `hosts` (exact, or `*.suffix`). `host-net` never follows
/// redirects, so each plugin follows its own, and only to hosts it means to
/// reach.
pub fn redirect_target(from: &str, location: &str, hosts: &[&str]) -> Option<String> {
    let location = location.trim();
    let url = if location.starts_with("https://") {
        location.to_string()
    } else if location.starts_with('/') && !location.starts_with("//") {
        let origin_end = from
            .strip_prefix("https://")
            .and_then(|rest| rest.find('/').map(|i| i + "https://".len()))
            .unwrap_or(from.len());
        format!("{}{location}", &from[..origin_end])
    } else {
        return None;
    };
    let host = url["https://".len()..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host.contains(['@', ':']) {
        return None;
    }
    hosts
        .iter()
        .any(|allowed| match allowed.strip_prefix("*.") {
            Some(suffix) => host
                .strip_suffix(suffix)
                .is_some_and(|label| label.ends_with('.') && label.len() > 1),
            None => host == *allowed,
        })
        .then_some(url)
}

/// What to do with a response to a request for `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hop {
    /// Not a redirect: this response is the answer.
    Final,
    /// A redirect to an allowed host.
    Follow(String),
    /// A redirect elsewhere, or without a `Location`.
    Refused,
}

pub fn hop(from: &str, status: u16, headers: &[(String, String)], hosts: &[&str]) -> Hop {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Hop::Final;
    }
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
        .and_then(|(_, location)| redirect_target(from, location, hosts))
        .map_or(Hop::Refused, Hop::Follow)
}

/// An image's media type from its first bytes.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && &bytes[8..12] == b"avif" {
        Some("image/avif")
    } else {
        None
    }
}

/// `s` trimmed, or `None` when that leaves nothing.
pub fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isbn10s_convert_and_bad_check_digits_are_refused() {
        assert_eq!(isbn13("0593135202").as_deref(), Some("9780593135204"));
        assert_eq!(isbn13("0-8044-2957-X").as_deref(), Some("9780804429573"));
        assert_eq!(
            isbn13("978-0-593-13520-4").as_deref(),
            Some("9780593135204")
        );
        assert_eq!(isbn13("9780593135205"), None, "bad ISBN-13 check digit");
        assert_eq!(isbn13("0593135203"), None, "bad ISBN-10 check digit");
        assert_eq!(isbn13("B08G9PRS1K"), None);
        assert_eq!(isbn13("12345"), None);
    }

    #[test]
    fn hints_parse_what_the_scanner_sends() {
        let hints = Hints::parse(&[
            "author:Andy Weir".into(),
            "author:Second Author".into(),
            "narrator:Ray Porter".into(),
            "isbn:0593135202".into(),
            "asin:b08g9prs1k".into(),
            "language:eng".into(),
            "series:Stormlight".into(),
            "series-position:Book 2".into(),
            "duration-ms:58200000".into(),
            "gutenberg:1342".into(),
            "season:1".into(),
            "nonsense".into(),
            "open-library:works/OL166894W".into(),
            "wikidata:Q1316473".into(),
            "Not An Id:x".into(),
        ]);
        assert_eq!(hints.authors, ["Andy Weir", "Second Author"]);
        assert_eq!(hints.narrators, ["Ray Porter"]);
        assert_eq!(hints.isbn.as_deref(), Some("9780593135204"));
        assert_eq!(hints.asin.as_deref(), Some("B08G9PRS1K"));
        assert_eq!(hints.language.as_deref(), Some("en"));
        assert_eq!(hints.series_position.as_deref(), Some("2"));
        assert_eq!(hints.duration_ms, Some(58_200_000));
        assert_eq!(hints.gutenberg, Some(1342));
        assert_eq!(
            hints.ids_in("open-library").collect::<Vec<_>>(),
            ["works/OL166894W"]
        );
        assert_eq!(hints.ids_in("wikidata").collect::<Vec<_>>(), ["Q1316473"]);
        assert_eq!(hints.ids.len(), 2, "{:?}", hints.ids);
    }

    #[test]
    fn roles_normalize_from_free_text() {
        assert_eq!(normalize_role("Translator"), Some("Translator"));
        assert_eq!(normalize_role("translated by"), Some("Translator"));
        assert_eq!(normalize_role("Narrator"), Some("Narrator"));
        assert_eq!(normalize_role("Read by"), Some("Narrator"));
        assert_eq!(normalize_role("Illustrations"), Some("Illustrator"));
        assert_eq!(normalize_role("Editor"), Some("Editor"));
        assert_eq!(normalize_role("edt"), Some("Editor"));
        assert_eq!(normalize_role("Author"), Some("Author"));
        assert_eq!(normalize_role(""), Some("Author"));
        assert_eq!(normalize_role("Afterword"), None);
        assert_eq!(normalize_role("Cover Artist"), None);
    }

    #[test]
    fn series_positions_clean_up() {
        assert_eq!(series_position("Book 1").as_deref(), Some("1"));
        assert_eq!(series_position("1").as_deref(), Some("1"));
        assert_eq!(series_position("2.50").as_deref(), Some("2.5"));
        assert_eq!(series_position("Book Three").as_deref(), Some("3"));
        assert_eq!(series_position("Books 1-3").as_deref(), Some("1-3"));
        assert_eq!(series_position("01").as_deref(), Some("1"));
        assert_eq!(series_position(""), None);
        assert_eq!(series_position("Prequel"), None);
        assert_eq!(position_from_f64(1.0).as_deref(), Some("1"));
        assert_eq!(position_from_f64(2.5).as_deref(), Some("2.5"));
    }

    #[test]
    fn languages_map_to_iso639_1() {
        assert_eq!(iso639_1("eng").as_deref(), Some("en"));
        assert_eq!(iso639_1("ger").as_deref(), Some("de"));
        assert_eq!(iso639_1("deu").as_deref(), Some("de"));
        assert_eq!(iso639_1("English").as_deref(), Some("en"));
        assert_eq!(iso639_1("pt-BR").as_deref(), Some("pt"));
        assert_eq!(iso639_1("klingon"), None);
    }

    #[test]
    fn loose_dates_become_iso() {
        assert_eq!(loose_date("2021-05-04").as_deref(), Some("2021-05-04"));
        assert_eq!(
            loose_date("2021-05-04T07:00:00Z").as_deref(),
            Some("2021-05-04")
        );
        assert_eq!(loose_date("1991-12").as_deref(), Some("1991-12"));
        assert_eq!(loose_date("1968").as_deref(), Some("1968"));
        assert_eq!(loose_date("May 04, 2021").as_deref(), Some("2021-05-04"));
        assert_eq!(loose_date("1 May 2021").as_deref(), Some("2021-05-01"));
        assert_eq!(loose_date("September 2010").as_deref(), Some("2010-09"));
        assert_eq!(
            loose_date("18 de enero de 2024").as_deref(),
            Some("2024"),
            "a month name in another language is dropped, not guessed"
        );
        assert_eq!(loose_date("c1980").as_deref(), None);
        assert_eq!(loose_date("unknown"), None);
    }

    #[test]
    fn html_strips_to_paragraphs() {
        let html = "<p><b>THE #1 </b><i>BESTSELLER</i></p> <p>Ryland Grace &amp; Rocky&#39;s   mission.</p><p>Line one<br/>line two</p>";
        assert_eq!(
            strip_html(html),
            "THE #1 BESTSELLER\n\nRyland Grace & Rocky's mission.\n\nLine one\nline two"
        );
        assert_eq!(strip_html("a &lt; b &#x2014; c"), "a < b \u{2014} c");
        assert_eq!(strip_html("AT&T"), "AT&T");
    }

    #[test]
    fn titles_compare_loosely() {
        assert_eq!(
            title_similarity("Project Hail Mary", "Project Hail Mary (Unabridged)"),
            1.0
        );
        assert_eq!(title_similarity("The Way of Kings", "Way of Kings"), 1.0);
        assert!(title_similarity("The Way of Kings", "The Way of Kings: Book One") >= 0.9);
        assert!(title_similarity("Dune", "Dune Messiah") < 0.6);
        assert!(title_similarity("Les Misérables", "Les Miserables") == 1.0);
    }

    #[test]
    fn names_compare_across_catalog_spellings() {
        assert_eq!(name_similarity("Austen, Jane", "Jane Austen"), 1.0);
        assert!(name_similarity("J. R. R. Tolkien", "John Ronald Reuel Tolkien") >= 0.9);
        assert!(name_similarity("Andy Weir", "Brandon Sanderson") < 0.5);
        assert_eq!(natural_name("Wells, H. G. (Herbert George)"), "H. G. Wells");
        assert_eq!(
            natural_name("King, Martin Luther, Jr."),
            "King, Martin Luther, Jr."
        );
        assert_eq!(names_match(&[], &["A".into()]), None);
    }

    #[test]
    fn redirects_are_followed_only_to_allowed_https_hosts() {
        let hosts = ["openlibrary.org", "*.us.archive.org"];
        let from = "https://openlibrary.org/isbn/9780593135204.json";
        assert_eq!(
            redirect_target(from, "/books/OL30036715M.json", &hosts).as_deref(),
            Some("https://openlibrary.org/books/OL30036715M.json")
        );
        assert_eq!(
            redirect_target(
                from,
                "https://ia800100.us.archive.org/view_archive.php?x=1",
                &hosts
            )
            .as_deref(),
            Some("https://ia800100.us.archive.org/view_archive.php?x=1")
        );
        assert_eq!(
            redirect_target(from, "https://evil.example/x", &hosts),
            None
        );
        assert_eq!(
            redirect_target(from, "http://openlibrary.org/x", &hosts),
            None
        );
        assert_eq!(redirect_target(from, "//openlibrary.org/x", &hosts), None);
        assert_eq!(
            redirect_target(from, "https://openlibrary.org@evil.example/", &hosts),
            None
        );
        assert_eq!(
            redirect_target(from, "https://us.archive.org/x", &hosts),
            None
        );

        // Open Library's answer to an ISBN lookup, as recorded.
        let headers = vec![
            ("content-type".to_string(), "text/html".to_string()),
            (
                "Location".to_string(),
                "https://openlibrary.org/books/OL30036715M.json".to_string(),
            ),
        ];
        assert_eq!(
            hop(from, 302, &headers, &hosts),
            Hop::Follow("https://openlibrary.org/books/OL30036715M.json".into())
        );
        assert_eq!(hop(from, 200, &headers, &hosts), Hop::Final);
        assert_eq!(hop(from, 404, &[], &hosts), Hop::Final);
        assert_eq!(hop(from, 302, &[], &hosts), Hop::Refused);
    }

    #[test]
    fn images_are_sniffed_by_content() {
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(sniff_image(b"<html>"), None);
    }

    #[test]
    fn confidence_weighs_runtime_title_and_author() {
        assert_eq!(runtime_closeness(30_000), 1.0);
        assert!((runtime_closeness(300_000) - 0.6).abs() < 1e-6);
        assert_eq!(runtime_closeness(-700_000), 0.0);

        let exact = Evidence {
            title: 1.0,
            author: Some(1.0),
            runtime_delta_ms: Some(20_000),
            ..Evidence::default()
        };
        assert_eq!(exact.confidence(), 1.0);
        let off_by_ten_minutes = Evidence {
            runtime_delta_ms: Some(600_000),
            ..exact
        };
        assert!((off_by_ten_minutes.confidence() - 0.3).abs() < 1e-6);
        let wrong_author = Evidence {
            author: Some(0.2),
            ..exact
        };
        assert_eq!(wrong_author.confidence(), UNCONFIRMED_CAP);
        let no_author_named = Evidence {
            author: None,
            ..exact
        };
        assert_eq!(no_author_named.confidence(), UNCONFIRMED_CAP);
        let book = Evidence {
            title: 1.0,
            author: Some(0.9),
            language_matches: Some(true),
            ..Evidence::default()
        };
        assert!(book.confidence() > 0.95);
        let wrong_language = Evidence {
            language_matches: Some(false),
            ..book
        };
        assert!(wrong_language.confidence() < 0.85);
        let wrong_title = Evidence {
            title: 0.3,
            ..exact
        };
        assert!(wrong_title.confidence() <= 0.3);
        let other_title = Evidence {
            title: 0.6,
            ..exact
        };
        assert_eq!(other_title.confidence(), UNCONFIRMED_CAP);
    }
}
