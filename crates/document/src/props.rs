//! 属性: a document's front matter — the YAML between a Markdown file's
//! opening `---` lines, a DocxXML page's `<properties>` — read the way
//! Obsidian's Properties read it. Only what the property panel shows is
//! understood: top-level `key: value` with a text, number, `true`/`false`,
//! date or date-time value, or a list of such. Anything else (a nested map,
//! a block scalar `|`, anchors) is `Value::Raw` and kept as written.
//!
//! The text is the truth: `Document::props` holds it, and every edit
//! (`set`, `remove`, `rename`) rewrites only the lines of the property it
//! touches, so comments, blank lines, key order and what we don't understand
//! stay byte for byte. See docs/design/front-matter.md.

use std::ops::Range;

/// A property's type, as the panel offers them (Obsidian's six).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind { Text, List, Number, Checkbox, Date, DateTime }

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Text, Kind::List, Kind::Number, Kind::Checkbox, Kind::Date, Kind::DateTime];

    pub fn label(self) -> &'static str {
        match self { Kind::Text => "文本", Kind::List => "列表", Kind::Number => "数字", Kind::Checkbox => "复选框", Kind::Date => "日期", Kind::DateTime => "日期和时间" }
    }

    /// The data table's glyph for the same kind of field (`assets/icons`).
    pub fn glyph(self) -> &'static str {
        match self { Kind::Text => "ft-text", Kind::List => "ft-multi", Kind::Number => "ft-number", Kind::Checkbox => "ft-check", Kind::Date | Kind::DateTime => "ft-date" }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    List(Vec<String>),
    /// As written (`5`, `4.50`, `-1e3`), so an untouched one keeps its form.
    Number(String),
    Checkbox(bool),
    /// `YYYY-MM-DD`.
    Date(String),
    /// `YYYY-MM-DDTHH:MM[:SS…]`, a space for the `T` too.
    DateTime(String),
    /// YAML the panel doesn't edit: the property's lines as written, key line
    /// included, without the last line break.
    Raw(String),
}

/// Keys whose value is a list even when empty or written as one word (Obsidian's built-ins).
pub const LIST_KEYS: [&str; 3] = ["tags", "aliases", "cssclasses"];

impl Value {
    /// The type the panel shows `self` as, under `key`.
    pub fn kind(&self, key: &str) -> Option<Kind> {
        Some(match self {
            Value::Raw(_) => return None,
            // Obsidian's `tags: a` (or `tags:`): one item, or none
            _ if LIST_KEYS.contains(&key) => Kind::List,
            Value::Text(_) => Kind::Text,
            Value::List(_) => Kind::List,
            Value::Number(_) => Kind::Number,
            Value::Checkbox(_) => Kind::Checkbox,
            Value::Date(_) => Kind::Date,
            Value::DateTime(_) => Kind::DateTime,
        })
    }

    /// One line of text for it: a list's items joined by `, `, a raw value's YAML after the key.
    pub fn display(&self) -> String {
        match self {
            Value::Text(s) | Value::Number(s) | Value::Date(s) | Value::DateTime(s) => s.clone(),
            Value::List(v) => v.join(", "),
            Value::Checkbox(b) => b.to_string(),
            Value::Raw(s) => {
                let after = s.split_once(':').map_or(s.as_str(), |(_, r)| r);
                after.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
            }
        }
    }

    /// The items a list shows (one for a single value under a list key: Obsidian's `tags: a`).
    pub fn items(&self) -> Vec<String> {
        match self { Value::List(v) => v.clone(), Value::Raw(_) => vec![], v => Some(v.display()).filter(|s| !s.is_empty()).into_iter().collect() }
    }

    /// `self` as `kind`: what carries over does (a number's text, a list's first item); words that
    /// don't fit stay words (`typed` keeps them so too), never dropped.
    pub fn convert(&self, kind: Kind) -> Value {
        let text = match self { Value::List(v) => v.first().cloned().unwrap_or_default(), Value::Raw(_) => String::new(), v => v.display() };
        let fits = match kind {
            Kind::Number => is_number(&text), Kind::Date | Kind::DateTime => is_date(&text) || is_datetime(&text),
            Kind::Checkbox => matches!(self, Value::Checkbox(_)) || text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false"),
            Kind::Text | Kind::List => true,
        };
        if !fits && !text.is_empty() { return Value::Text(if matches!(self, Value::List(_)) { self.display() } else { text }) }
        match kind {
            Kind::Text => Value::Text(if matches!(self, Value::List(_)) { self.display() } else { text }),
            Kind::List => Value::List(match self { Value::List(v) => v.clone(), _ if text.is_empty() => vec![], _ => vec![text] }),
            Kind::Number => Value::Number(if is_number(&text) { text } else { String::new() }),
            Kind::Checkbox => Value::Checkbox(matches!(self, Value::Checkbox(true)) || text.eq_ignore_ascii_case("true")),
            Kind::Date => Value::Date(if is_datetime(&text) || is_date(&text) { text[..10].to_string() } else { String::new() }),
            Kind::DateTime => Value::DateTime(if is_datetime(&text) { text } else if is_date(&text) { format!("{text}T00:00") } else { String::new() }),
        }
    }

    /// What was typed into a `kind` field (a list's items one by one, so not here).
    pub fn typed(kind: Kind, s: &str) -> Value {
        let s = s.trim();
        match kind {
            Kind::Number if is_number(s) || s.is_empty() => Value::Number(s.into()),
            Kind::Date if is_date(s) || s.is_empty() => Value::Date(s.into()),
            Kind::DateTime if s.is_empty() => Value::DateTime(String::new()),
            Kind::DateTime if is_datetime(s) => Value::DateTime(s.replacen(' ', "T", 1)),
            Kind::DateTime if is_date(s) => Value::DateTime(format!("{s}T00:00")),
            Kind::Checkbox => Value::Checkbox(s.eq_ignore_ascii_case("true")),
            Kind::List => Value::List(s.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()),
            // what doesn't fit its type is kept as words
            _ => Value::Text(s.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub key: String,
    pub value: Value,
    /// The property's lines in the source, last line break included.
    pub span: Range<usize>,
    /// Where its key ends in the source (the `:` after it).
    pub key_end: usize,
}

/// The properties `src` holds, in order. A key written twice is listed twice (the panel shows the first).
pub fn parse(src: &str) -> Vec<Prop> {
    let lines: Vec<(usize, &str)> = src.split_inclusive('\n').scan(0, |at, l| { let s = *at; *at += l.len(); Some((s, l)) }).collect();
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let (start, line) = lines[i];
        let Some((key, key_len)) = key_of(line) else { i += 1; continue };
        let mut j = i + 1;
        // its value's further lines: indented, or a list's `- ` at the margin
        let goes_on = |l: &str| l.starts_with([' ', '\t']) && !l.trim().is_empty() || l.starts_with("- ") || l.trim_end() == "-";
        loop {
            // blank lines with more of the value after them are the value's too
            let k = (j..lines.len()).find(|&k| !lines[k].1.trim().is_empty()).unwrap_or(lines.len());
            if k < lines.len() && goes_on(lines[k].1) { j = k + 1 } else { break }
        }
        let end = lines.get(j).map_or(src.len(), |l| l.0);
        let text = &src[start..end];
        let rest = &line[key_len + 1..];
        let value = value_of(rest, &lines[i + 1..j].iter().map(|l| l.1).collect::<Vec<_>>()).unwrap_or_else(|| Value::Raw(text.trim_end_matches(['\n', '\r']).to_string()));
        out.push(Prop { key, value, span: start..end, key_end: start + key_len });
        i = j;
    }
    out
}

/// The first property named `key`.
pub fn get(src: &str, key: &str) -> Option<Prop> { parse(src).into_iter().find(|p| p.key == key) }

/// `src` with `key` set to `value`: its lines rewritten where it is, or added at the end.
pub fn set(src: &str, key: &str, value: &Value) -> String {
    let nl = newline(src);
    match get(src, key) {
        Some(p) => {
            let keyed = &src[p.span.start..p.key_end];
            format!("{}{}{}", &src[..p.span.start], entry(keyed, value, nl), &src[p.span.end..])
        }
        None => {
            let sep = if src.is_empty() || src.ends_with('\n') { "" } else { nl };
            format!("{src}{sep}{}", entry(&key_text(key), value, nl))
        }
    }
}

/// `src` without `key`'s lines.
pub fn remove(src: &str, key: &str) -> String {
    match get(src, key) { Some(p) => format!("{}{}", &src[..p.span.start], &src[p.span.end..]), None => src.to_string() }
}

/// `src` with `from` called `to` (nothing when `to` is taken or empty).
pub fn rename(src: &str, from: &str, to: &str) -> String {
    let to = to.trim();
    if to.is_empty() || to == from || get(src, to).is_some() { return src.to_string() }
    match get(src, from) { Some(p) => format!("{}{}{}", &src[..p.span.start], key_text(to), &src[p.key_end..]), None => src.to_string() }
}

/// `src` with `key` moved to position `to` among the properties.
pub fn move_to(src: &str, key: &str, to: usize) -> String {
    let props = parse(src);
    let Some(from) = props.iter().position(|p| p.key == key) else { return src.to_string() };
    let to = to.min(props.len() - 1);
    if from == to { return src.to_string() }
    let nl = newline(src);
    let line = |p: &Prop| { let t = &src[p.span.clone()]; if t.ends_with('\n') { t.to_string() } else { format!("{t}{nl}") } };
    let moving = line(&props[from]);
    let cut = format!("{}{}", &src[..props[from].span.start], &src[props[from].span.end..]);
    let rest = parse(&cut);
    let at = rest.get(to).map_or(cut.len(), |p| p.span.start);
    let sep = if at == cut.len() && !cut.is_empty() && !cut.ends_with('\n') { nl } else { "" };
    let mut out = format!("{}{sep}{moving}{}", &cut[..at], &cut[at..]);
    if !src.ends_with('\n') && out.ends_with('\n') { out.truncate(out.trim_end_matches(['\n', '\r']).len()); }
    out
}

/// Three-way merge, property by property: each side's change of one
/// property wins over the other's leaving it; where both changed the same
/// one differently, ours does (and the flag says so). Starts from ours, so
/// its comments and order stay.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> (String, bool) {
    let (b, t) = (parse(base), parse(theirs));
    let of = |ps: &[Prop], k: &str| ps.iter().find(|p| p.key == k).map(|p| p.value.clone());
    let mut out = ours.to_string();
    let mut clash = false;
    for p in &t {
        let (was, mine) = (of(&b, &p.key), get(&out, &p.key).map(|p| p.value));
        if was.as_ref() == Some(&p.value) || mine.as_ref() == Some(&p.value) { continue }
        if mine == was { out = set(&out, &p.key, &p.value) } else { clash = true }
    }
    for p in &b {
        if of(&t, &p.key).is_some() { continue }
        match get(&out, &p.key) { Some(m) if m.value == p.value => out = remove(&out, &p.key), Some(_) => clash = true, None => {} }
    }
    (out, clash)
}

/// The page's tags: its `tags` (Obsidian also reads `tag`), without a leading `#`, each once.
pub fn tags(src: &str) -> Vec<String> { named_items(src, &["tags", "tag"], true) }

/// The other names the page answers to (`aliases`, or `alias`): `[[别名]]` finds it.
pub fn aliases(src: &str) -> Vec<String> { named_items(src, &["aliases", "alias"], false) }

fn named_items(src: &str, keys: &[&str], tag: bool) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in parse(src).into_iter().filter(|p| keys.contains(&p.key.as_str())) {
        for i in p.value.items() {
            // Obsidian's older `tags: a, b` (and `a b`) are several
            let parts: Vec<&str> = if tag { i.split([',', ' ']).collect() } else { vec![i.as_str()] };
            for t in parts {
                let t = t.trim();
                let t = if tag { t.trim_start_matches('#') } else { t };
                if !t.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(t)) { out.push(t.to_string()) }
            }
        }
    }
    out
}

/// The `#标签` written in `text` (a line of a page, code aside), as Obsidian
/// reads them: `#` after a space, the line's start or a full-width mark (`，`),
/// then letters, digits, `_`, `-` and `/`, not all digits. Without the `#`.
pub fn body_tags(text: &str, out: &mut Vec<String>) {
    for (_, t) in tag_spans(text) { if !out.iter().any(|o| o.eq_ignore_ascii_case(t)) { out.push(t.to_string()) } }
}

/// Where `body_tags` finds each tag in `text`: the range of `#` and the tag, and the tag.
pub fn tag_spans(text: &str) -> Vec<(Range<usize>, &str)> {
    let mut out = vec![];
    if !text.contains('#') { return out }
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        if c == '#' && prev.is_none_or(|p| p.is_whitespace() || !p.is_ascii() && !p.is_alphanumeric()) {
            let rest = &text[i + 1..];
            let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))).unwrap_or(rest.len());
            let t = rest[..end].trim_end_matches('/');
            if !t.is_empty() && !t.chars().all(|c| c.is_ascii_digit()) { out.push((i..i + 1 + t.len(), t)) }
        }
        prev = Some(c);
    }
    out
}

/// A new property's name: `base`, else `base 1`, `base 2`…
pub fn free_key(src: &str, base: &str) -> String {
    let taken: Vec<String> = parse(src).into_iter().map(|p| p.key).collect();
    std::iter::once(base.to_string()).chain((1..).map(|n| format!("{base} {n}"))).find(|k| !taken.contains(k)).unwrap()
}

/// Whether `src` says nothing (no property, no comment).
pub fn is_empty(src: &str) -> bool { src.trim().is_empty() }

fn newline(src: &str) -> &'static str { if src.contains("\r\n") { "\r\n" } else { "\n" } }

/// A key at the start of `line` and the length of its text (up to its `:`).
fn key_of(line: &str) -> Option<(String, usize)> {
    if line.starts_with([' ', '\t', '#', '-', '\r', '\n']) || line.starts_with("---") || line.is_empty() { return None }
    if line.starts_with(['"', '\'']) {
        let close = closing_quote(line)?;
        if !line[close + 1..].starts_with(':') { return None }
        return Some((unquote(&line[..=close])?, close + 1));
    }
    let b = line.as_bytes();
    let colon = (0..b.len()).find(|&i| b[i] == b':' && b.get(i + 1).is_none_or(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r')))?;
    let key = line[..colon].trim_end();
    (!key.is_empty() && !key.contains(" #") && !key.starts_with(['[', '{', '&', '*', '!', '|', '>', '?', '%', '@', '`'])).then(|| (key.to_string(), colon))
}

/// Where the quoted string `s` opens with closes: not at a quote escaped by `\` (in "…") or doubled (in '…').
fn closing_quote(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let q = *b.first()?;
    let mut i = 1;
    loop {
        match b.get(i)? {
            b'\\' if q == b'"' => i += 2,
            c if *c == q && q == b'\'' && b.get(i + 1) == Some(&b'\'') => i += 2,
            c if *c == q => return Some(i),
            _ => i += 1,
        }
    }
}

/// The value after a key's `:` (`rest`, its line break included) and its further lines; None: Raw.
fn value_of(rest: &str, more: &[&str]) -> Option<Value> {
    let first = uncomment(rest.trim());
    if !more.is_empty() {
        if !first.is_empty() { return None }
        let mut items = vec![];
        let more: Vec<&str> = more.iter().copied().filter(|l| !l.trim().is_empty()).collect();
        let indent = more[0].len() - more[0].trim_start().len();
        for l in more {
            let t = l.trim_end_matches(['\n', '\r']);
            if t.len() - t.trim_start().len() != indent { return None }
            let t = t.trim_start();
            let item = if t == "-" { "" } else { t.strip_prefix("- ")? };
            items.push(item_of(uncomment(item.trim()))?);
        }
        return Some(Value::List(items));
    }
    if first.is_empty() || first == "~" || first == "null" { return Some(Value::Text(String::new())) }
    if let Some(inner) = first.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?;
        if inner.trim().is_empty() { return Some(Value::List(vec![])) }
        return split_flow(inner)?.into_iter().map(|i| item_of(i.trim())).collect::<Option<Vec<_>>>().map(Value::List);
    }
    if first.starts_with(['{', '&', '*', '!', '|', '>', '%', '@', '`']) { return None }
    if first.starts_with(['"', '\'']) { return unquote(first).map(Value::Text) }
    Some(match first {
        "true" | "True" | "TRUE" => Value::Checkbox(true),
        "false" | "False" | "FALSE" => Value::Checkbox(false),
        s if is_number(s) => Value::Number(s.into()),
        s if is_date(s) => Value::Date(s.into()),
        s if is_datetime(s) => Value::DateTime(s.into()),
        s if s.contains(": ") => return None,
        s => Value::Text(s.into()),
    })
}

/// A list item: a word or a quoted string, nothing nested.
fn item_of(s: &str) -> Option<String> {
    if s.starts_with(['"', '\'']) { return unquote(s) }
    (!s.starts_with(['[', '{', '&', '*', '!', '|', '>', '%', '@', '`', '-', '#']) && !s.contains(": ")).then(|| s.to_string())
}

/// A flow list's items (between its brackets), split at commas outside quotes; None for one nested.
fn split_flow(s: &str) -> Option<Vec<&str>> {
    let mut out = vec![];
    let (mut start, mut quote) = (0, None);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '[' | ']' | '{' | '}') => return None,
            (None, ',') => { out.push(&s[start..i]); start = i + 1; }
            _ => {}
        }
    }
    out.push(&s[start..]);
    Some(out)
}

/// A plain value without its ` # comment`.
fn uncomment(s: &str) -> &str {
    if s.starts_with(['"', '\'']) {
        return match closing_quote(s) { Some(i) if s[i + 1..].trim_start().starts_with('#') && s[i + 1..].starts_with([' ', '\t']) => &s[..=i], _ => s };
    }
    match s.find(" #") { Some(i) => s[..i].trim_end(), None => if s.starts_with('#') { "" } else { s } }
}

fn unquote(s: &str) -> Option<String> {
    if let Some(inner) = s.strip_prefix('\'') {
        let inner = inner.strip_suffix('\'')?;
        return (!inner.replace("''", "").contains('\'')).then(|| inner.replace("''", "'"));
    }
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => out.push(match chars.next()? { 'n' => '\n', 't' => '\t', 'r' => '\r', '0' => '\0', c @ ('"' | '\\' | '/' | ' ') => c, _ => return None }),
            c => out.push(c),
        }
    }
    Some(out)
}

pub fn is_number(s: &str) -> bool {
    let s = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mant, exp) = match s.find(['e', 'E']) { Some(i) => (&s[..i], Some(&s[i + 1..])), None => (s, None) };
    let (int, frac) = mant.split_once('.').map_or((mant, None), |(a, b)| (a, Some(b)));
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    (digits(int) || int.is_empty() && frac.is_some_and(digits)) && frac.is_none_or(|f| f.is_empty() && digits(int) || digits(f))
        && exp.is_none_or(|e| digits(e.strip_prefix(['-', '+']).unwrap_or(e)))
        // `0123` is a word to YAML 1.2 readers, and a phone number to people
        && !(int.len() > 1 && int.starts_with('0'))
}

pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && [0, 1, 2, 3, 5, 6, 8, 9].iter().all(|&i| b[i].is_ascii_digit())
        && (1..=12).contains(&s[5..7].parse::<u8>().unwrap_or(0)) && (1..=31).contains(&s[8..10].parse::<u8>().unwrap_or(0))
}

pub fn is_datetime(s: &str) -> bool {
    if s.len() < 16 || !s.is_char_boundary(10) || !is_date(&s[..10]) || !matches!(s.as_bytes()[10], b'T' | b' ') { return false }
    let t = &s[11..];
    let b = t.as_bytes();
    b.len() >= 5 && b[2] == b':' && b[..2].iter().chain(&b[3..5]).all(u8::is_ascii_digit)
        && t[5..].bytes().all(|c| c.is_ascii_digit() || matches!(c, b':' | b'.' | b'+' | b'-' | b'Z'))
}

/// A key as YAML writes it: as is when that reads back the same, else quoted.
fn key_text(key: &str) -> String {
    if key_of(&format!("{key}: x")).is_some_and(|(k, _)| k == key) { key.to_string() } else { quoted(key) }
}

/// `value` under `keyed` (the key's text, as written), one line break after.
fn entry(keyed: &str, value: &Value, nl: &str) -> String {
    match value {
        Value::Raw(s) => format!("{s}{nl}"),
        // `[]`: an empty `key:` reads back as an empty text
        Value::List(v) if v.is_empty() => format!("{keyed}: []{nl}"),
        Value::List(v) => format!("{keyed}:{nl}{}", v.iter().map(|i| format!("  - {}{nl}", item_text(i))).collect::<String>()),
        Value::Text(s) | Value::Number(s) | Value::Date(s) | Value::DateTime(s) if s.is_empty() => format!("{keyed}:{nl}"),
        Value::Number(s) if is_number(s) => format!("{keyed}: {s}{nl}"),
        Value::Date(s) if is_date(s) => format!("{keyed}: {s}{nl}"),
        Value::DateTime(s) if is_datetime(s) => format!("{keyed}: {s}{nl}"),
        Value::Checkbox(b) => format!("{keyed}: {b}{nl}"),
        Value::Text(s) | Value::Number(s) | Value::Date(s) | Value::DateTime(s) => format!("{keyed}: {}{nl}", scalar(s)),
    }
}

/// Words as a YAML scalar that reads back as those words: plain when it can be.
fn scalar(s: &str) -> String {
    let plain = !s.is_empty() && s.trim() == s && !s.contains(['\n', '\r', '\t']) && !s.contains(": ") && !s.contains(" #") && !s.ends_with(':')
        && !s.starts_with(['[', ']', '{', '}', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '#', ',', '?', '-', ':'])
        && value_of(&format!(" {s}\n"), &[]) == Some(Value::Text(s.to_string()));
    if plain { s.to_string() } else { quoted(s) }
}

/// A list item as written: plain when it reads back the same (`- 2024`
/// stays a plain `2024`, as Obsidian writes it), else as `scalar` writes it.
fn item_text(s: &str) -> String {
    let plain = !s.is_empty() && s.trim() == s && !s.contains(['\n', '\r', '\t']) && !s.contains(" #") && !s.ends_with(':')
        && !s.starts_with(['?', ':', ',', ']', '}']) && !matches!(s, "~" | "null" | "Null" | "NULL") && item_of(s).as_deref() == Some(s);
    if plain { s.to_string() } else { scalar(s) }
}

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c { '"' => out.push_str("\\\""), '\\' => out.push_str("\\\\"), '\n' => out.push_str("\\n"), '\t' => out.push_str("\\t"), '\r' => out.push_str("\\r"), c => out.push(c) }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "title: 三体\n# 评论\nrating: 5\ndone: false\ndate: 2026-12-05\nstart: 2026-12-05T14:30\ntags:\n  - 小说\n  - \"科幻\"\naliases: [a, 'b c']\nnested:\n  x: 1\nbody: |\n  text\nlink: \"[[某篇]]\"\nempty:\n";

    fn values(src: &str) -> Vec<(String, Value)> { parse(src).into_iter().map(|p| (p.key, p.value)).collect() }

    #[test]
    fn reads_obsidian_types() {
        use Value::*;
        let v = values(SRC);
        assert_eq!(v[0], ("title".into(), Text("三体".into())));
        assert_eq!(v[1].1, Number("5".into()));
        assert_eq!(v[2].1, Checkbox(false));
        assert_eq!(v[3].1, Date("2026-12-05".into()));
        assert_eq!(v[4].1, DateTime("2026-12-05T14:30".into()));
        assert_eq!(v[5].1, List(vec!["小说".into(), "科幻".into()]));
        assert_eq!(v[6].1, List(vec!["a".into(), "b c".into()]));
        assert_eq!(v[7].1, Raw("nested:\n  x: 1".into()));
        assert_eq!(v[8].1, Raw("body: |\n  text".into()));
        assert_eq!(v[9].1, Text("[[某篇]]".into()));
        assert_eq!(v[10].1, Text("".into()));
        assert_eq!(v.len(), 11);
    }

    #[test]
    fn edits_touch_only_their_lines() {
        let out = set(SRC, "rating", &Value::Number("4".into()));
        assert_eq!(out, SRC.replace("rating: 5", "rating: 4"));
        let out = set(SRC, "tags", &Value::List(vec!["小说".into()]));
        assert_eq!(out, SRC.replace("  - 小说\n  - \"科幻\"\n", "  - 小说\n"));
        assert_eq!(remove(SRC, "nested"), SRC.replace("nested:\n  x: 1\n", ""));
        assert_eq!(rename(SRC, "rating", "评分"), SRC.replace("rating:", "评分:"));
        assert_eq!(rename(SRC, "rating", "title"), SRC);
        // untouched: the same text back
        let p = get(SRC, "aliases").unwrap();
        assert_eq!(set(SRC, "aliases", &p.value), SRC.replace("aliases: [a, 'b c']\n", "aliases:\n  - a\n  - b c\n"));
        assert_eq!(set("", "a", &Value::Text("x".into())), "a: x\n");
        assert_eq!(set("a: 1", "b", &Value::Checkbox(true)), "a: 1\nb: true\n");
        assert_eq!(set("a: 1\r\n", "b", &Value::List(vec!["x".into()])), "a: 1\r\nb:\r\n  - x\r\n");
    }

    #[test]
    fn words_that_look_like_something_else_are_quoted() {
        for s in ["true", "5", "2026-12-05", "a: b", "#x", "- y", "[[某篇]]", " pad", "x #y", "a\nb", "null", "", "0123", "'q'", "\"q\""] {
            let src = set("", "k", &Value::Text(s.into()));
            assert_eq!(get(&src, "k").unwrap().value, Value::Text(s.into()), "{s:?} → {src:?}");
        }
        for k in ["a b", "a: b", "#k", "- k", "\"k\"", "k #c"] {
            let src = set("", k, &Value::Text("v".into()));
            assert_eq!(get(&src, k).map(|p| p.key), Some(k.to_string()), "{k:?} → {src:?}");
        }
    }

    #[test]
    fn moves_keep_every_line() {
        let src = "a: 1\nb:\n  - x\nc: 3\n";
        assert_eq!(move_to(src, "c", 0), "c: 3\na: 1\nb:\n  - x\n");
        assert_eq!(move_to(src, "a", 2), "b:\n  - x\nc: 3\na: 1\n");
        assert_eq!(move_to("a: 1\nb: 2", "a", 1), "b: 2\na: 1");
    }

    #[test]
    fn merges_property_by_property() {
        let base = "a: 1\nb: 2\nc: 3\n";
        assert_eq!(merge3(base, "a: 9\nb: 2\nc: 3\n", "a: 1\nb: 8\n"), ("a: 9\nb: 8\n".into(), false));
        assert_eq!(merge3(base, "a: 9\nb: 2\nc: 3\n", "a: 7\nb: 2\nc: 3\nd: x\n"), ("a: 9\nb: 2\nc: 3\nd: x\n".into(), true));
    }

    /// Front matter as Obsidian, Hugo and people write it: every property
    /// reads, and setting or removing any one leaves the others as they were.
    #[test]
    fn obsidian_front_matter_edits_one_property_at_a_time() {
        use Value::*;
        let src = "title: \"It's: here\" # 标题\nsub: 'a ''b'''\ntags: 日记\naliases:\n- 别名\n- \"2024\"\n\n- 第三\ncssclasses: wide\ncreated: 2024-01-05 10:30\nupdated: 2024-01-05T10:30:00.000Z\npublish: yes\nversion: 1.2.0\nphone: 0123\nsource: https://example.com/a#b\nrating: .5\nempty: ~\nlist: []\nmore:\n  - 2024\n  - true\n  - \"#x\" # c\ndesc: >-\n  long\n\n  text\nnested:\n  a: [1, 2]\n";
        let v = values(src);
        let want = [
            ("title", Text("It's: here".into())), ("sub", Text("a 'b'".into())), ("tags", Text("日记".into())),
            ("aliases", List(vec!["别名".into(), "2024".into(), "第三".into()])), ("cssclasses", Text("wide".into())),
            ("created", DateTime("2024-01-05 10:30".into())), ("updated", DateTime("2024-01-05T10:30:00.000Z".into())),
            ("publish", Text("yes".into())), ("version", Text("1.2.0".into())), ("phone", Text("0123".into())),
            ("source", Text("https://example.com/a#b".into())), ("rating", Number(".5".into())), ("empty", Text("".into())),
            ("list", List(vec![])), ("more", List(vec!["2024".into(), "true".into(), "#x".into()])),
            ("desc", Raw("desc: >-\n  long\n\n  text".into())), ("nested", Raw("nested:\n  a: [1, 2]".into())),
        ];
        assert_eq!(v, want.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>());
        assert_eq!(v[2].1.kind("tags"), Some(Kind::List));
        assert_eq!(v[2].1.items(), ["日记"]);
        assert_eq!(v[4].1.kind("cssclasses"), Some(Kind::List));
        for (k, val) in &v {
            let others = |s: &str| values(s).into_iter().filter(|(x, _)| x != k).collect::<Vec<_>>();
            let all = others(src);
            let same = set(src, k, val);
            assert_eq!(values(&same), v, "{k} set to itself: {same}");
            let changed = set(src, k, &Text("新".into()));
            assert_eq!(others(&changed), all, "{k} changed: {changed}");
            assert_eq!(get(&changed, k).unwrap().value, Text("新".into()));
            let gone = remove(src, k);
            assert_eq!(values(&gone), all, "{k} removed: {gone}");
        }
        // a list's items keep the form they were written in
        assert_eq!(set("more:\n  - 2024\n", "more", &List(vec!["2024".into(), "新".into()])), "more:\n  - 2024\n  - 新\n");
        // a tag added to `tags: 日记` makes it a list
        let t = set(src, "tags", &List([v[2].1.items(), vec!["读书".into()]].concat()));
        assert!(t.contains("tags:\n  - 日记\n  - 读书\n"), "{t}");
        // CRLF throughout
        let crlf = src.replace('\n', "\r\n");
        assert_eq!(values(&crlf).len(), v.len());
        assert_eq!(set(&crlf, "rating", &Number("4".into())), crlf.replace("rating: .5", "rating: 4"));
    }

    #[test]
    fn tags_and_aliases() {
        assert_eq!(tags("tags:\n  - 读书\n  - \"#科幻\"\n  - 读书\n"), ["读书", "科幻"]);
        assert_eq!(tags("tags: a, b c\n"), ["a", "b", "c"]);
        assert_eq!(tags("tag: x\n"), ["x"]);
        assert_eq!(aliases("aliases: [三体 I, Three Body]\n"), ["三体 I", "Three Body"]);
        assert_eq!(aliases("alias: 别名\n"), ["别名"]);
        let mut t = vec![];
        body_tags("今天 #读书/科幻 读了 #2024 和 a#b，#书单。", &mut t);
        assert_eq!(t, ["读书/科幻", "书单"]);
    }

    #[test]
    fn conversions() {
        assert_eq!(Value::Text("5".into()).convert(Kind::Number), Value::Number("5".into()));
        assert_eq!(Value::Text("x".into()).convert(Kind::List), Value::List(vec!["x".into()]));
        assert_eq!(Value::List(vec!["a".into(), "b".into()]).convert(Kind::Text), Value::Text("a, b".into()));
        assert_eq!(Value::Date("2026-12-05".into()).convert(Kind::DateTime), Value::DateTime("2026-12-05T00:00".into()));
        assert_eq!(Value::typed(Kind::Number, "x"), Value::Text("x".into()));
        // what doesn't fit isn't lost
        assert_eq!(Value::Text("hello".into()).convert(Kind::Date), Value::Text("hello".into()));
        assert_eq!(Value::List(vec!["a".into(), "b".into()]).convert(Kind::Checkbox), Value::Text("a, b".into()));
        assert_eq!(Value::Text("".into()).convert(Kind::Number), Value::Number("".into()));
        assert_eq!(Value::typed(Kind::DateTime, "2026-12-05 08:00"), Value::DateTime("2026-12-05T08:00".into()));
    }
}
