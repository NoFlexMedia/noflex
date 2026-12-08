// SPDX-License-Identifier: AGPL-3.0-only
//
// What a PDF says about itself: its document information dictionary
// (Title, Author, Subject, Keywords) and its XMP packet.
//
// Only a few capped windows of the file are read, never the whole of it:
// the tail for the trailer, the cross-reference entries of the objects
// wanted, and those objects. A document whose trailer or objects sit in
// compressed streams (PDF 1.5 object streams) can't be read this way; it
// keeps its file name, though its XMP packet is still found where it's
// stored plainly, as most writers store it. What PDFs say is often a
// tool's leftover ("Microsoft Word - draft.docx", "Administrator"), so
// such values are dropped and the names stand.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use quick_xml::{Reader, XmlVersion, escape::resolve_xml_entity, events::Event};

use super::{BookInfo, Role, plain_text, split_names};

/// How much of the end is read for `startxref` and the trailer.
const TAIL: u64 = 64 * 1024;
/// How much of the file at an object's offset is read for its dictionary.
const OBJECT_WINDOW: u64 = 64 * 1024;
/// How much of the head and the tail is searched for an object no
/// cross-reference table places, or for an XMP packet.
const SEARCH_WINDOW: u64 = 1024 * 1024;
/// The most of an XMP packet read.
const MAX_XMP: u64 = 512 * 1024;
/// How deep dictionaries and arrays may nest before the parser stops.
const MAX_DEPTH: usize = 16;
/// The most keywords a PDF may make subjects of: past it, they're an
/// index, not genres.
const MAX_KEYWORDS: usize = 8;

/// What the PDF at `path` says, its XMP packet over its information
/// dictionary, with tools' leftovers dropped.
///
/// # Errors
///
/// Fails only when the file can't be read; a PDF that can't be made sense
/// of says nothing.
pub(crate) fn read_pdf(path: &Path) -> io::Result<BookInfo> {
    let mut pdf = Pdf::open(path)?;
    let trailer = pdf.trailer()?;
    // An encrypted document's strings are ciphertext.
    let info = match (&trailer.info, trailer.encrypted) {
        (Some(reference), false) => pdf
            .dictionary(*reference)?
            .map(|dict| from_info(&dict))
            .unwrap_or_default(),
        _ => BookInfo::default(),
    };
    let xmp = match pdf.catalog_xmp(&trailer)? {
        Some(xmp) => Some(xmp),
        None => pdf.scan_xmp()?,
    };
    let xmp = xmp.map(|packet| parse_xmp(&packet)).unwrap_or_default();
    Ok(xmp.or(info))
}

/// An indirect object's number and generation.
type ObjRef = (u32, u16);

/// What the trailer points at.
#[derive(Debug, Default)]
struct Trailer {
    info: Option<ObjRef>,
    root: Option<ObjRef>,
    encrypted: bool,
}

struct Pdf {
    file: File,
    len: u64,
    /// Where the last cross-reference section starts, once the trailer
    /// is read.
    startxref: Option<u64>,
}

impl Pdf {
    fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            file,
            len,
            startxref: None,
        })
    }

    /// Up to `cap` bytes from `offset`.
    fn read_at(&mut self, offset: u64, cap: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if offset >= self.len {
            return Ok(bytes);
        }
        self.file.seek(SeekFrom::Start(offset))?;
        (&mut self.file).take(cap).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// The trailer's `/Info`, `/Root` and `/Encrypt`: from the classic
    /// trailer in the tail, or the dictionary of the cross-reference stream
    /// `startxref` names, which carries the same keys in plain text.
    fn trailer(&mut self) -> io::Result<Trailer> {
        let tail = self.read_at(self.len.saturating_sub(TAIL), TAIL)?;
        self.startxref = rfind(&tail, b"startxref").and_then(|at| {
            let number = Lexer::new(tail.get(at + 9..)?).integer()?;
            u64::try_from(number).ok()
        });
        let mut trailer = Trailer::default();
        let mut read_keys = |dict: &Dict| {
            trailer.info = trailer.info.or(dict.reference(b"Info"));
            trailer.root = trailer.root.or(dict.reference(b"Root"));
            trailer.encrypted |= dict.get(b"Encrypt").is_some();
        };
        // The last trailer is the newest; an updated file appends one.
        if let Some(at) = rfind(&tail, b"trailer")
            && let Some(Value::Dict(dict)) = Lexer::new(&tail[at + 7..]).value(0)
        {
            read_keys(&dict);
        }
        if let Some(offset) = self.startxref {
            let section = self.read_at(offset, OBJECT_WINDOW)?;
            if let Some(dict) = object_dictionary(&section) {
                read_keys(&dict);
            }
        }
        Ok(trailer)
    }

    /// The dictionary of object `reference`, or `None` where it can't be
    /// found or isn't stored plainly.
    fn dictionary(&mut self, reference: ObjRef) -> io::Result<Option<Dict>> {
        let Some(offset) = self.locate(reference)? else {
            return Ok(None);
        };
        let window = self.read_at(offset, OBJECT_WINDOW)?;
        Ok(object_dictionary(&window))
    }

    /// Where object `reference` starts: by the classic cross-reference
    /// table `startxref` names, else by searching the head and the tail.
    fn locate(&mut self, (number, generation): ObjRef) -> io::Result<Option<u64>> {
        let header = format!("{number} {generation} obj");
        if let Some(offset) = self.xref_offset(number)? {
            let found = self.read_at(offset, header.len() as u64 + 32)?;
            if find(&found, header.as_bytes()).is_some() {
                return Ok(Some(offset));
            }
        }
        for at in [self.len.saturating_sub(SEARCH_WINDOW), 0] {
            let window = self.read_at(at, SEARCH_WINDOW)?;
            let mut from = 0;
            while let Some(found) = window.get(from..).and_then(|w| find(w, header.as_bytes())) {
                let start = from + found;
                // `12 0 obj` mustn't match inside `112 0 obj`.
                let alone = start == 0 || !window[start - 1].is_ascii_digit();
                if alone {
                    return Ok(Some(at + start as u64));
                }
                from = start + 1;
            }
        }
        Ok(None)
    }

    /// Object `number`'s offset from the classic `xref` table at
    /// `startxref`, without following earlier sections.
    fn xref_offset(&mut self, number: u32) -> io::Result<Option<u64>> {
        let Some(startxref) = self.startxref else {
            return Ok(None);
        };
        let table = self.read_at(startxref, OBJECT_WINDOW)?;
        let Some(rest) = table.strip_prefix(b"xref") else {
            return Ok(None);
        };
        let mut lexer = Lexer::new(rest);
        // Subsections: `first count`, then `count` 20-byte entries.
        while let Some(first) = lexer.integer() {
            let Some(count) = lexer.integer() else {
                break;
            };
            lexer.skip_space();
            let (Ok(first), Ok(count)) = (u32::try_from(first), u32::try_from(count)) else {
                break;
            };
            let entries = lexer.position();
            if (first..first.saturating_add(count)).contains(&number) {
                let at = entries + (number - first) as usize * 20;
                let Some(entry) = rest.get(at..at + 18) else {
                    return Ok(None);
                };
                let offset = std::str::from_utf8(&entry[..10])
                    .ok()
                    .and_then(|o| o.parse::<u64>().ok());
                return Ok(offset.filter(|_| entry[17] == b'n'));
            }
            if !lexer.advance(count as usize * 20) {
                break;
            }
        }
        Ok(None)
    }

    /// The XMP packet the catalog's `/Metadata` names, where its stream
    /// isn't compressed.
    fn catalog_xmp(&mut self, trailer: &Trailer) -> io::Result<Option<Vec<u8>>> {
        let Some(root) = trailer.root else {
            return Ok(None);
        };
        let Some(metadata) = self
            .dictionary(root)?
            .and_then(|c| c.reference(b"Metadata"))
        else {
            return Ok(None);
        };
        let Some(offset) = self.locate(metadata)? else {
            return Ok(None);
        };
        let window = self.read_at(offset, MAX_XMP)?;
        match object_dictionary(&window) {
            Some(dict) if dict.get(b"Filter").is_none() => Ok(packet(&window)),
            _ => Ok(None),
        }
    }

    /// The first XMP packet in the head or the tail that describes a PDF,
    /// not an image placed in it.
    fn scan_xmp(&mut self) -> io::Result<Option<Vec<u8>>> {
        for at in [0, self.len.saturating_sub(SEARCH_WINDOW)] {
            let window = self.read_at(at, SEARCH_WINDOW + MAX_XMP)?;
            let mut from = 0;
            while let Some(found) = window.get(from..).and_then(|w| find(w, b"<?xpacket begin")) {
                let start = from + found;
                if let Some(packet) = packet(&window[start..])
                    && (find(&packet, b"application/pdf").is_some()
                        || find(&packet, b"ns.adobe.com/pdf/1.3/").is_some())
                {
                    return Ok(Some(packet));
                }
                from = start + 1;
            }
            if self.len <= SEARCH_WINDOW {
                break;
            }
        }
        Ok(None)
    }
}

/// The XMP packet starting in `bytes`, through its end marker or the end
/// of its `x:xmpmeta`.
fn packet(bytes: &[u8]) -> Option<Vec<u8>> {
    let start = find(bytes, b"<?xpacket begin").or_else(|| find(bytes, b"<x:xmpmeta"))?;
    let body = &bytes[start..];
    let end =
        find(body, b"<?xpacket end").or_else(|| find(body, b"</x:xmpmeta>").map(|at| at + 12))?;
    Some(body[..end].to_vec())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// The dictionary of the object starting `window` (`N G obj << … >>`).
fn object_dictionary(window: &[u8]) -> Option<Dict> {
    let at = find(window.get(..window.len().min(64))?, b"obj")?;
    match Lexer::new(&window[at + 3..]).value(0)? {
        Value::Dict(dict) => Some(dict),
        _ => None,
    }
}

/// A PDF value, as far as metadata needs one.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(Vec<u8>),
    Name(Vec<u8>),
    Integer(i64),
    Reference(ObjRef),
    Dict(Dict),
    Other,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Dict(Vec<(Vec<u8>, Value)>);

impl Dict {
    fn get(&self, key: &[u8]) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn reference(&self, key: &[u8]) -> Option<ObjRef> {
        match self.get(key)? {
            Value::Reference(reference) => Some(*reference),
            _ => None,
        }
    }

    fn text(&self, key: &[u8]) -> Option<String> {
        match self.get(key)? {
            Value::Text(bytes) => Some(decode_text(bytes)),
            _ => None,
        }
    }
}

/// A forgiving reader of PDF's object syntax over a window of bytes; any
/// fault ends the value it was reading.
struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Lexer<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn position(&self) -> usize {
        self.at
    }

    fn advance(&mut self, by: usize) -> bool {
        match self.at.checked_add(by).filter(|to| *to <= self.bytes.len()) {
            Some(to) => {
                self.at = to;
                true
            }
            None => false,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
                    self.at += 1;
                }
            } else if byte.is_ascii_whitespace() || byte == 0 {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    /// A whole number; the lexer stays put where there's none.
    fn integer(&mut self) -> Option<i64> {
        self.skip_space();
        let start = self.at;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.at += 1;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        let number = std::str::from_utf8(&self.bytes[start..self.at])
            .ok()?
            .parse()
            .ok();
        if number.is_none() {
            self.at = start;
        }
        number
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_space();
        match self.peek()? {
            b'/' => {
                self.at += 1;
                Some(Value::Name(self.name()))
            }
            b'(' => {
                self.at += 1;
                self.literal().map(Value::Text)
            }
            b'<' if self.bytes.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                self.dict(depth).map(Value::Dict)
            }
            b'<' => {
                self.at += 1;
                self.hex().map(Value::Text)
            }
            b'[' => {
                self.at += 1;
                loop {
                    self.skip_space();
                    match self.peek()? {
                        b']' => {
                            self.at += 1;
                            return Some(Value::Other);
                        }
                        _ => {
                            self.value(depth + 1)?;
                        }
                    }
                }
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                let Some(number) = self.integer() else {
                    // A real; nothing metadata needs.
                    while self
                        .peek()
                        .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-'))
                    {
                        self.at += 1;
                    }
                    return Some(Value::Other);
                };
                if self.peek() == Some(b'.') {
                    while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'.') {
                        self.at += 1;
                    }
                    return Some(Value::Other);
                }
                // `12 0 R` is a reference; look ahead without committing.
                let after = self.at;
                if let Some(generation) = self.integer() {
                    self.skip_space();
                    if self.peek() == Some(b'R')
                        && let (Ok(number), Ok(generation)) =
                            (u32::try_from(number), u16::try_from(generation))
                    {
                        self.at += 1;
                        return Some(Value::Reference((number, generation)));
                    }
                }
                self.at = after;
                Some(Value::Integer(number))
            }
            byte if byte.is_ascii_alphabetic() => {
                // `true`, `null`: nothing metadata needs.
                while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
                    self.at += 1;
                }
                Some(Value::Other)
            }
            _ => None,
        }
    }

    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(byte) = self.peek() {
            if byte.is_ascii_whitespace() || b"/()<>[]{}%".contains(&byte) {
                break;
            }
            self.at += 1;
            if byte == b'#'
                && let Some(decoded) = self
                    .bytes
                    .get(self.at..self.at + 2)
                    .and_then(|hex| std::str::from_utf8(hex).ok())
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(decoded);
                self.at += 2;
            } else {
                out.push(byte);
            }
        }
        out
    }

    fn dict(&mut self, depth: usize) -> Option<Dict> {
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            match self.peek()? {
                b'>' => {
                    self.at += 1;
                    if self.peek() == Some(b'>') {
                        self.at += 1;
                    }
                    return Some(Dict(entries));
                }
                b'/' => {
                    self.at += 1;
                    let key = self.name();
                    let value = self.value(depth + 1)?;
                    entries.push((key, value));
                }
                _ => return None,
            }
        }
    }

    /// A `( … )` string's bytes, escapes resolved, parentheses balanced.
    fn literal(&mut self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut open = 1usize;
        loop {
            let byte = self.peek()?;
            self.at += 1;
            match byte {
                b'(' => {
                    open += 1;
                    out.push(byte);
                }
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Some(out);
                    }
                    out.push(byte);
                }
                b'\\' => {
                    let escaped = self.peek()?;
                    self.at += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'0'..=b'7' => {
                            let mut code = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(digit @ b'0'..=b'7') => {
                                        code = code * 8 + u32::from(digit - b'0');
                                        self.at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((code & 0xff) as u8);
                        }
                        // A backslash before a line end joins the lines.
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                _ => out.push(byte),
            }
        }
    }

    /// A `< … >` string's bytes; an odd last digit is followed by 0.
    fn hex(&mut self) -> Option<Vec<u8>> {
        let mut digits = Vec::new();
        loop {
            let byte = self.peek()?;
            self.at += 1;
            match byte {
                b'>' => break,
                b if b.is_ascii_hexdigit() => digits.push(b),
                b if b.is_ascii_whitespace() => {}
                _ => return None,
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(b'0');
        }
        digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            })
            .collect()
    }
}

/// A text string as PDF writes it: UTF-16BE behind its byte order mark,
/// UTF-8 behind its own (PDF 2.0), else PDFDocEncoding.
fn decode_text(bytes: &[u8]) -> String {
    if let Some(utf16) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units: Vec<u16> = utf16
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(utf8) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(utf8).into_owned();
    }
    bytes.iter().map(|b| pdf_doc_char(*b)).collect()
}

/// A PDFDocEncoding byte's character: Latin-1 but for 0x18–0x1F and
/// 0x80–0xA0.
fn pdf_doc_char(byte: u8) -> char {
    const LOW: [char; 8] = ['˘', 'ˇ', 'ˆ', '˙', '˝', '˛', '˚', '˜'];
    const HIGH: [char; 33] = [
        '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚',
        '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł', 'œ', 'š', 'ž', '\u{fffd}', '€',
    ];
    match byte {
        0x18..=0x1f => LOW[usize::from(byte - 0x18)],
        0x80..=0xa0 => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// `value` unless it's a tool's leftover rather than something a person
/// wrote: a file name, a word processor's "Microsoft Word - …", a
/// placeholder or account name, or nothing but punctuation.
pub(crate) fn meaningful(value: &str) -> Option<String> {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if !value.chars().any(char::is_alphanumeric) {
        return None;
    }
    let lower = value.to_lowercase();
    const PLACEHOLDERS: &[&str] = &[
        "untitled",
        "administrator",
        "admin",
        "user",
        "owner",
        "unknown",
        "author",
        "title",
    ];
    // InDesign's "Untitled-1", Word's "untitled document".
    let untitled = lower.strip_prefix("untitled").is_some_and(|rest| {
        let rest = rest.trim_start_matches([' ', '-', '_']);
        rest.is_empty() || rest == "document" || rest.bytes().all(|b| b.is_ascii_digit())
    });
    const TOOL_PREFIXES: &[&str] = &[
        "microsoft word - ",
        "microsoft powerpoint - ",
        "microsoft excel - ",
    ];
    const FILE_SUFFIXES: &[&str] = &[
        ".doc", ".docx", ".indd", ".pdf", ".tex", ".qxd", ".qxp", ".rtf", ".odt", ".dvi",
    ];
    if PLACEHOLDERS.contains(&lower.as_str())
        || untitled
        || TOOL_PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
        || FILE_SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
    {
        return None;
    }
    Some(value)
}

/// What a document information dictionary says.
fn from_info(dict: &Dict) -> BookInfo {
    let mut info = BookInfo {
        title: dict.text(b"Title").as_deref().and_then(meaningful),
        description: dict
            .text(b"Subject")
            .as_deref()
            .and_then(meaningful)
            .and_then(|subject| plain_text(&subject)),
        ..Default::default()
    };
    if let Some(author) = dict.text(b"Author") {
        for name in split_names(&author) {
            if let Some(name) = meaningful(&name) {
                info.credit(Role::Author, &name);
            }
        }
    }
    if let Some(keywords) = dict.text(b"Keywords") {
        info.subjects = keywords_of(keywords.split([',', ';']));
    }
    info
}

/// `keywords` as subjects, or none when there are too many, or any too
/// long, to be genres.
fn keywords_of<'a>(keywords: impl Iterator<Item = &'a str>) -> Vec<String> {
    let keywords: Vec<String> = keywords.filter_map(meaningful).collect();
    if keywords.len() > MAX_KEYWORDS || keywords.iter().any(|k| k.chars().count() > 40) {
        return Vec::new();
    }
    keywords
}

/// What an XMP packet says: Dublin Core's title, creators, description,
/// language and subjects, and an ISBN wherever a schema keeps one.
pub(crate) fn parse_xmp(xml: &[u8]) -> BookInfo {
    /// The properties read, by qualified name as XMP writers prefix them.
    const PROPERTIES: &[&str] = &[
        "dc:title",
        "dc:creator",
        "dc:description",
        "dc:language",
        "dc:subject",
        "dc:identifier",
        "xmp:Identifier",
        "prism:isbn",
        "prism:eIssn",
        "pdfx:ISBN",
        "pdfx:isbn",
        "pdf:Keywords",
        "booklandia:ISBN",
    ];
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    /// A property's values, each with its `xml:lang`.
    type Values = Vec<(Option<String>, String)>;
    let mut found: Vec<(String, Values)> = Vec::new();
    let mut property: Option<usize> = None;
    let mut depth = 0usize;
    let mut property_depth = 0usize;
    let mut text_open = false;
    while let Ok(event) = reader.read_event_into(&mut buf) {
        let (e, empty) = match event {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(_) => {
                if property.is_some() && depth == property_depth {
                    property = None;
                }
                text_open = false;
                depth = depth.saturating_sub(1);
                buf.clear();
                continue;
            }
            Event::Text(e) => {
                if let (Some(index), true) = (property, text_open)
                    && let Some((_, value)) = found[index].1.last_mut()
                {
                    value.push_str(&e);
                }
                buf.clear();
                continue;
            }
            Event::GeneralRef(e) => {
                if let (Some(index), true) = (property, text_open)
                    && let Some((_, value)) = found[index].1.last_mut()
                {
                    match e.resolve_char_ref() {
                        Ok(Some(c)) => value.push(c),
                        _ => {
                            if let Some(entity) = resolve_xml_entity(&e) {
                                value.push_str(entity);
                            }
                        }
                    }
                }
                buf.clear();
                continue;
            }
            Event::Eof => break,
            _ => {
                buf.clear();
                continue;
            }
        };
        let name = e.name().as_ref().to_string();
        if !empty {
            depth += 1;
        }
        // Simple properties may sit as attributes of a description.
        if name == "rdf:Description" {
            for attr in e.attributes().flatten() {
                let key = attr.key.as_ref().to_string();
                if PROPERTIES.contains(&key.as_str())
                    && let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0)
                {
                    found.push((key, vec![(None, value.into_owned())]));
                }
            }
        } else if property.is_none() && PROPERTIES.contains(&name.as_str()) && !empty {
            found.push((name, vec![(None, String::new())]));
            property = Some(found.len() - 1);
            property_depth = depth;
            text_open = true;
        } else if let Some(index) = property
            && name == "rdf:li"
        {
            let lang = e.attributes().flatten().find_map(|attr| {
                (attr.key.as_ref() == "xml:lang")
                    .then(|| {
                        attr.normalized_value(XmlVersion::Implicit1_0)
                            .ok()
                            .map(|v| v.into_owned())
                    })
                    .flatten()
            });
            found[index].1.push((lang, String::new()));
            text_open = !empty;
        }
        buf.clear();
    }

    let values = |key: &str| -> Vec<String> {
        found
            .iter()
            .filter(|(name, _)| name == key)
            .flat_map(|(_, values)| values.iter().map(|(_, v)| v.trim().to_string()))
            .filter(|v| !v.is_empty())
            .collect()
    };
    // A language alternative's default, else its first.
    let alternative = |key: &str| -> Option<String> {
        let all: Vec<&(Option<String>, String)> = found
            .iter()
            .filter(|(name, _)| name == key)
            .flat_map(|(_, values)| values.iter())
            .filter(|(_, v)| !v.trim().is_empty())
            .collect();
        all.iter()
            .find(|(lang, _)| lang.as_deref() == Some("x-default"))
            .or(all.first())
            .map(|(_, v)| v.trim().to_string())
    };
    let mut info = BookInfo {
        title: alternative("dc:title").as_deref().and_then(meaningful),
        description: alternative("dc:description")
            .as_deref()
            .and_then(meaningful)
            .and_then(|d| plain_text(&d)),
        language: values("dc:language")
            .iter()
            .find_map(|l| noflex_core::text::iso639_1(l)),
        ..Default::default()
    };
    for creator in values("dc:creator") {
        if let Some(name) = meaningful(&creator) {
            info.credit(Role::Author, &name);
        }
    }
    let subjects = values("dc:subject");
    info.subjects = if subjects.is_empty() {
        values("pdf:Keywords")
            .first()
            .map(|k| keywords_of(k.split([',', ';'])))
            .unwrap_or_default()
    } else {
        keywords_of(subjects.iter().map(String::as_str))
    };
    for key in ["prism:isbn", "pdfx:ISBN", "pdfx:isbn", "booklandia:ISBN"] {
        for value in values(key) {
            info.identify(Some("isbn"), &value);
        }
    }
    for key in ["dc:identifier", "xmp:Identifier"] {
        for value in values(key) {
            // Only what names itself an ISBN; a bare number in an
            // identifier is as likely a DOI's or a tool's.
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("urn:isbn:") || lower.starts_with("isbn") {
                info.identify(None, &value);
            }
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// A classic PDF with its objects, an `xref` table and a trailer.
    fn pdf(objects: &[&[u8]], trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", index + 1).as_bytes());
            out.extend(*body);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend(format!("trailer\n{trailer}\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        out
    }

    fn write(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    const XMP: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"
     xmlns:prism="http://prismstandard.org/namespaces/basic/2.0/"
     xmlns:pdf="http://ns.adobe.com/pdf/1.3/" pdf:Producer="Acrobat"
     prism:isbn="978-0-306-40615-7">
   <dc:format>application/pdf</dc:format>
   <dc:title><rdf:Alt><rdf:li xml:lang="fr">Le Titre</rdf:li><rdf:li xml:lang="x-default">The Title &amp; More</rdf:li></rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>Ada Lovelace</rdf:li><rdf:li>Administrator</rdf:li><rdf:li>Charles Babbage</rdf:li></rdf:Seq></dc:creator>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">Notes on the engine.</rdf:li></rdf:Alt></dc:description>
   <dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>
   <dc:subject><rdf:Bag><rdf:li>Computing</rdf:li><rdf:li>History</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    #[test]
    fn an_info_dictionary_names_a_pdf() {
        let bytes = pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>",
                b"<< /Type /Pages /Kids [] /Count 0 >>",
                b"<< /Title (The Analytical \\(Engine\\)) /Author <FEFF004100640061002000420079007200f8006e>\n\
                   /Subject (On \\344ngines\\\n and more) /Keywords (computing; history)\n\
                   /Producer (pdfTeX) /CreationDate (D:20200101) >>",
            ],
            "<< /Size 4 /Root 1 0 R /Info 3 0 R >>",
        );
        let file = write(&bytes);
        let info = read_pdf(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("The Analytical (Engine)"));
        assert_eq!(info.names(Role::Author).collect::<Vec<_>>(), ["Ada Byrøn"]);
        assert_eq!(info.description.as_deref(), Some("On ängines and more"));
        assert_eq!(info.subjects, ["computing", "history"]);
    }

    #[test]
    fn xmp_wins_over_the_info_dictionary() {
        let stream = format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{XMP}\nendstream",
            XMP.len()
        );
        let bytes = pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>",
                b"<< /Type /Pages /Kids [] /Count 0 >>",
                b"<< /Title (Microsoft Word - draft.docx) /Author (Someone) >>",
                stream.as_bytes(),
            ],
            "<< /Size 5 /Root 1 0 R /Info 3 0 R >>",
        );
        let file = write(&bytes);
        let info = read_pdf(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("The Title & More"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Ada Lovelace", "Charles Babbage"]
        );
        assert_eq!(info.description.as_deref(), Some("Notes on the engine."));
        assert_eq!(info.language.as_deref(), Some("en"));
        assert_eq!(info.subjects, ["Computing", "History"]);
        assert_eq!(info.isbn.as_deref(), Some("9780306406157"));
    }

    #[test]
    fn junk_says_nothing() {
        let bytes = pdf(
            &[
                b"<< /Type /Catalog >>",
                b"<< /Title (Microsoft Word - Chapter 1.docx) /Author (owner) /Subject (   ) >>",
            ],
            "<< /Size 3 /Root 1 0 R /Info 2 0 R >>",
        );
        let file = write(&bytes);
        assert_eq!(read_pdf(file.path()).unwrap(), BookInfo::default());
        for junk in [
            "untitled",
            "Untitled-1",
            "Untitled document",
            "Administrator",
            "USER",
            "--- !!",
            "",
            "book.indd",
            "thesis.TEX",
            "layout.qxd",
            "scan.pdf",
        ] {
            assert_eq!(meaningful(junk), None, "{junk}");
        }
        assert_eq!(
            meaningful("  Untitled  Symphony ").as_deref(),
            Some("Untitled Symphony")
        );
    }

    #[test]
    fn an_encrypted_info_dictionary_is_left_alone() {
        let bytes = pdf(
            &[
                b"<< /Type /Catalog >>",
                b"<< /Title <8a7f3c> >>",
                b"<< /Filter /Standard >>",
            ],
            "<< /Size 4 /Root 1 0 R /Info 2 0 R /Encrypt 3 0 R >>",
        );
        let file = write(&bytes);
        assert_eq!(read_pdf(file.path()).unwrap(), BookInfo::default());
    }

    #[test]
    fn objects_without_a_table_are_found_by_searching() {
        // A cross-reference stream (compressed) the reader can't follow:
        // the trailer keys sit plainly in its dictionary, and the Info
        // object is found by its header.
        let mut bytes = b"%PDF-1.5\n1 0 obj\n<< /Type /Catalog >>\nendobj\n\
            12 0 obj\n<< /Title (Wrong) >>\nendobj\n\
            2 0 obj\n<< /Title (Searched For) >>\nendobj\n"
            .to_vec();
        let xref = bytes.len();
        bytes.extend(
            b"3 0 obj\n<< /Type /XRef /Size 13 /Root 1 0 R /Info 2 0 R /Filter /FlateDecode /Length 4 >>\n\
              stream\n\x78\x9c\x00\x00\nendstream\nendobj\n",
        );
        bytes.extend(format!("startxref\n{xref}\n%%EOF\n").as_bytes());
        let file = write(&bytes);
        let info = read_pdf(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("Searched For"));
    }

    #[test]
    fn a_plain_xmp_packet_is_found_without_a_catalog() {
        let bytes = format!(
            "%PDF-1.6\n5 0 obj\n<< /Length 9 >>\nstream\n{XMP}\nendstream\nendobj\n%%EOF\n"
        );
        let file = write(bytes.as_bytes());
        let info = read_pdf(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("The Title & More"));
        // An image's packet describes the image, not the document.
        let image = XMP
            .replace("application/pdf", "image/jpeg")
            .replace("ns.adobe.com/pdf/1.3/", "x");
        let bytes = format!("%PDF-1.6\nstream\n{image}\nendstream\n%%EOF\n");
        let file = write(bytes.as_bytes());
        assert_eq!(read_pdf(file.path()).unwrap().title, None);
    }

    #[test]
    fn hostile_files_fail_without_panicking() {
        let whole = pdf(
            &[
                b"<< /Type /Catalog /Metadata 3 0 R >>",
                b"<< /Title (A \\( (nested) \\101) /Author <FEFF00> /K [1 2 [3 << /A 1 0 R >>]] >>",
                b"<< /Length 5 >>\nstream\n<?xpacket begin<x:xmpmeta>\nendstream",
            ],
            "<< /Size 4 /Root 1 0 R /Info 2 0 R >>",
        );
        for len in 0..whole.len() {
            let file = write(&whole[..len]);
            let _ = read_pdf(file.path());
        }
        let mut bent = whole.clone();
        for at in (0..bent.len()).step_by(5) {
            bent[at] = b"(<[/0\\R>"[at % 8];
            let file = write(&bent);
            let _ = read_pdf(file.path());
        }
        let deep = format!(
            "%PDF\n1 0 obj\n{}\nendobj\ntrailer << /Info 1 0 R >>",
            "[".repeat(10_000)
        );
        let file = write(deep.as_bytes());
        let _ = read_pdf(file.path());
    }
}
