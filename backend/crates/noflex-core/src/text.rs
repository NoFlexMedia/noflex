// SPDX-License-Identifier: AGPL-3.0-only
//
// Small text helpers shared by the scanner, the metadata layer, and the
// GraphQL surface.

/// Slugify into stable key fragments (tag slugs, scan-sort keys).
/// Lower-cased, runs of non-alphanumeric chars collapsed to a single
/// `-`, leading/trailing dashes trimmed.
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = true; // suppresses leading dash
    for ch in input.chars().flat_map(|c| c.to_lowercase()) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Languages as files spell them: ISO 639-2 terminology, then bibliographic where
/// it differs, then ISO 639-1. Muxers use all three for the same language.
const LANGUAGE_SPELLINGS: &[&[&str]] = &[
    &["eng", "en"],
    &["fra", "fre", "fr"],
    &["deu", "ger", "de"],
    &["spa", "es"],
    &["ita", "it"],
    &["por", "pt"],
    &["nld", "dut", "nl"],
    &["swe", "sv"],
    &["nor", "no"],
    &["nob", "nb"],
    &["nno", "nn"],
    &["dan", "da"],
    &["fin", "fi"],
    &["isl", "ice", "is"],
    &["pol", "pl"],
    &["ces", "cze", "cs"],
    &["slk", "slo", "sk"],
    &["hun", "hu"],
    &["ron", "rum", "ro"],
    &["bul", "bg"],
    &["hrv", "hr"],
    &["srp", "sr"],
    &["slv", "sl"],
    &["ell", "gre", "el"],
    &["tur", "tr"],
    &["rus", "ru"],
    &["ukr", "uk"],
    &["ara", "ar"],
    &["heb", "he"],
    &["fas", "per", "fa"],
    &["hin", "hi"],
    &["ben", "bn"],
    &["tam", "ta"],
    &["tel", "te"],
    &["tha", "th"],
    &["vie", "vi"],
    &["ind", "id"],
    &["msa", "may", "ms"],
    &["zho", "chi", "zh"],
    &["jpn", "ja"],
    &["kor", "ko"],
];

/// `code`'s language in the one spelling used to compare them. An unknown code
/// keeps its own, lowercased.
pub fn canonical_language(code: &str) -> String {
    let code = code.trim().to_ascii_lowercase();
    LANGUAGE_SPELLINGS
        .iter()
        .find(|spellings| spellings.contains(&code.as_str()))
        .map_or(code, |spellings| spellings[0].to_string())
}

/// Languages as people write them in a book's metadata, by their ISO 639-1
/// code.
const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("english", "en"),
    ("french", "fr"),
    ("german", "de"),
    ("spanish", "es"),
    ("italian", "it"),
    ("portuguese", "pt"),
    ("dutch", "nl"),
    ("swedish", "sv"),
    ("norwegian", "no"),
    ("danish", "da"),
    ("finnish", "fi"),
    ("polish", "pl"),
    ("czech", "cs"),
    ("russian", "ru"),
    ("japanese", "ja"),
    ("chinese", "zh"),
    ("korean", "ko"),
    ("latin", "la"),
];

/// `code`'s ISO 639-1 code, from any spelling [`canonical_language`] knows, a
/// BCP 47 tag (`en-US`), or an English name ("English"); `None` for a
/// language with no two-letter code or one it doesn't know.
pub fn iso639_1(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_lowercase();
    let primary = code.split(['-', '_']).next().unwrap_or_default();
    if let Some((_, two)) = LANGUAGE_NAMES.iter().find(|(name, _)| *name == code) {
        return Some((*two).to_string());
    }
    if let Some(spellings) = LANGUAGE_SPELLINGS
        .iter()
        .find(|spellings| spellings.contains(&primary))
    {
        return spellings
            .last()
            .filter(|two| two.len() == 2)
            .map(|two| (*two).to_string());
    }
    (primary.len() == 2 && primary.bytes().all(|b| b.is_ascii_lowercase()))
        .then(|| primary.to_string())
}

/// `raw` as an ISBN-13: digits only, an ISBN-10 converted. `None` unless
/// its check digit holds.
pub fn isbn13(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    // Only separators may sit between the digits: "ISBN 0-306-40615-2" is
    // one, a sentence with numbers in it isn't.
    if raw
        .chars()
        .any(|c| !(c.is_ascii_digit() || matches!(c, 'X' | 'x' | '-' | ' ')))
        && !raw.trim().to_ascii_lowercase().starts_with("isbn")
    {
        return None;
    }
    match chars.len() {
        13 if chars.iter().all(char::is_ascii_digit) => {
            let digits: String = chars.iter().collect();
            (isbn13_check(&digits[..12]) == chars[12]).then_some(digits)
        }
        10 => {
            let sum: u32 = chars
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let value = if *c == 'X' && i == 9 {
                        10
                    } else {
                        c.to_digit(10)?
                    };
                    Some((10 - i as u32) * value)
                })
                .sum::<Option<u32>>()?;
            if !sum.is_multiple_of(11) {
                return None;
            }
            let stem = format!("978{}", chars[..9].iter().collect::<String>());
            let check = isbn13_check(&stem);
            Some(format!("{stem}{check}"))
        }
        _ => None,
    }
}

/// The check digit of an ISBN-13's first twelve digits.
fn isbn13_check(twelve: &str) -> char {
    let sum: u32 = twelve
        .chars()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
        .map(|(i, d)| if i % 2 == 0 { d } else { d * 3 })
        .sum();
    char::from_digit((10 - sum % 10) % 10, 10).unwrap_or('0')
}

/// `text` folded for ordering: lower-cased, common Latin accents and
/// ligatures spelled plainly, and runs of whitespace made one space. Byte
/// order of what comes out is the order a reader expects between Latin
/// names: "Émile" sorts with "emile", not after "zola".
pub fn sort_fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        for lower in ch.to_lowercase() {
            match fold_latin(lower) {
                Some(plain) => out.push_str(plain),
                None => out.push(lower),
            }
        }
    }
    out
}

/// A lower-case Latin letter with an accent or a ligature, spelled plainly.
fn fold_latin(ch: char) -> Option<&'static str> {
    Some(match ch {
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
        '‘' | '’' | '`' | '´' => "'",
        '“' | '”' => "\"",
        _ => return None,
    })
}

/// Words a title is ordered without when it starts with them.
const LEADING_ARTICLES: &[&str] = &["the ", "a ", "an "];

/// What a title or a series' name is ordered by: [`sort_fold`]ed, without
/// a leading English article, so "The Expanse" sorts under E.
pub fn title_sort_key(title: &str) -> String {
    let folded = sort_fold(title);
    for article in LEADING_ARTICLES {
        if let Some(rest) = folded.strip_prefix(article)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    folded
}

/// Words that belong to the surname after them: "Le Guin", "van Gogh".
const SURNAME_PARTICLES: &[&str] = &[
    "le", "la", "de", "du", "des", "del", "della", "der", "den", "di", "da", "das", "dos", "do",
    "van", "von", "ter", "ten", "st.", "st", "mac", "bin", "ibn", "al", "el",
];

/// Words that follow a name rather than being its surname.
const NAME_SUFFIXES: &[&str] = &[
    "jr.", "jr", "sr.", "sr", "ii", "iii", "iv", "phd", "ph.d.", "md", "m.d.",
];

/// A person's name as a shelf orders and heads it, surname first: "Ursula
/// K. Le Guin" reads "Le Guin, Ursula K.", "Martin Luther King Jr." reads
/// "King, Martin Luther, Jr.". A name already written with a comma, or
/// of one word, is kept as written.
pub fn person_sort_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.contains(',') {
        return name;
    }
    let mut words: Vec<&str> = name.split(' ').collect();
    let mut suffix = None;
    if words.len() > 2
        && let Some(last) = words.last()
        && NAME_SUFFIXES.contains(&last.to_lowercase().as_str())
    {
        suffix = words.pop();
    }
    if words.len() < 2 {
        return name;
    }
    let mut start = words.len() - 1;
    while start > 1 && SURNAME_PARTICLES.contains(&words[start - 1].to_lowercase().as_str()) {
        start -= 1;
    }
    let mut out = format!("{}, {}", words[start..].join(" "), words[..start].join(" "));
    if let Some(suffix) = suffix {
        out.push_str(", ");
        out.push_str(suffix);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_turn_surname_first() {
        assert_eq!(person_sort_name("Ursula K. Le Guin"), "Le Guin, Ursula K.");
        assert_eq!(person_sort_name("J. R. R.  Tolkien"), "Tolkien, J. R. R.");
        assert_eq!(person_sort_name("Vincent van Gogh"), "van Gogh, Vincent");
        assert_eq!(
            person_sort_name("Martin Luther King Jr."),
            "King, Martin Luther, Jr."
        );
        assert_eq!(person_sort_name("Sanderson, Brandon"), "Sanderson, Brandon");
        assert_eq!(person_sort_name("Homer"), "Homer");
        assert_eq!(
            person_sort_name("De Niro"),
            "Niro, De",
            "a particle never takes the whole name"
        );
    }

    #[test]
    fn sort_keys_fold_accents_and_drop_articles() {
        assert_eq!(sort_fold("  Émile   ZOLA "), "emile zola");
        assert_eq!(sort_fold("Straße"), "strasse");
        assert_eq!(title_sort_key("The Expanse"), "expanse");
        assert_eq!(title_sort_key("A Wizard of Earthsea"), "wizard of earthsea");
        assert_eq!(title_sort_key("The"), "the");
        assert_eq!(title_sort_key("Anathem"), "anathem");
    }

    #[test]
    fn isbns_come_to_thirteen_checked_digits() {
        assert_eq!(isbn13("0-306-40615-2").as_deref(), Some("9780306406157"));
        assert_eq!(
            isbn13("978-0-306-40615-7").as_deref(),
            Some("9780306406157")
        );
        assert_eq!(isbn13("ISBN 080442957X").as_deref(), Some("9780804429573"));
        assert_eq!(isbn13("0-306-40615-3"), None, "bad check digit");
        assert_eq!(isbn13("0b7c6ed4-8d6f-4b9a"), None);
        assert_eq!(isbn13("42"), None);
    }

    #[test]
    fn languages_come_to_two_letters() {
        for (written, code) in [
            ("en-US", Some("en")),
            ("eng", Some("en")),
            ("ger", Some("de")),
            ("French", Some("fr")),
            ("la", Some("la")),
            ("klingon", None),
            ("", None),
        ] {
            assert_eq!(iso639_1(written).as_deref(), code, "{written}");
        }
    }

    #[test]
    fn slugify_basic() {
        assert_eq!(slugify("The Matrix"), "the-matrix");
        assert_eq!(slugify("Director's Cut"), "director-s-cut");
        assert_eq!(slugify("  spaces  "), "spaces");
    }
}
