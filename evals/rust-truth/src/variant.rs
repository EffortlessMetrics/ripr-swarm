//! Wrong versions of the changed code: each old hunk put back, each mutant
//! that cargo-mutants lists for the diff, and each changed statement taken
//! out. The last one is the only operator defined here: RIPR makes claims
//! about deleted calls, and cargo-mutants has no such mutant.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The old text of every hunk outside tests, put back at once.
    Whole,
    /// The old text of one diff hunk, put back.
    Revert,
    /// A cargo-mutants change smaller than a function body.
    Expression,
    /// One changed statement whose value is unused, taken out.
    Deletion,
    /// A cargo-mutants replacement of a whole function body.
    Body,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Whole => "revert_change",
            Self::Revert => "revert_hunk",
            Self::Expression => "expression_mutant",
            Self::Deletion => "deleted_statement",
            Self::Body => "function_body_mutant",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub kind: Kind,
    pub file: String,
    /// Lines of the head version this variant changes, 1-based, inclusive.
    pub first_line: usize,
    pub last_line: usize,
    pub name: String,
    /// The complete file with only this change made.
    pub source: String,
    /// The file with [`UNKNOWN`] at the mutated place, in a form that parses.
    /// The compiler reports that name exactly when it reads the place under
    /// this configuration.
    pub probe: Option<String>,
    /// More files that change with `file`, complete.
    pub others: Vec<(String, String)>,
    /// The head version with blank lines where old code would push later lines
    /// down. A program that differs from head only as this one does holds the
    /// new line numbers and nothing of the old code. Empty: no line moves.
    pub shifted: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub file: String,
    pub old_lines: Vec<String>,
    pub new_start: usize,
    pub new_lines: Vec<String>,
}

fn range(text: &str) -> Option<(usize, usize)> {
    let text = text.get(1..)?;
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// Parses `git diff -U0 --no-color --no-ext-diff --no-renames` output.
pub fn parse_hunks(diff: &str) -> Result<Vec<Hunk>, String> {
    let mut hunks = Vec::new();
    let mut file: Option<String> = None;
    let mut lines = diff.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("diff --git ") {
            file = None;
        } else if let Some(path) = line.strip_prefix("+++ ") {
            file = path.strip_prefix("b/").map(str::to_string);
            if file.is_none() && path != "/dev/null" {
                return Err(format!("unreadable path in the diff: {path}"));
            }
        } else if let Some(header) = line.strip_prefix("@@ ") {
            let mut parts = header.split(' ');
            let old = parts.next().and_then(range);
            let new = parts.next().and_then(range);
            let (Some((_, old_count)), Some((new_start, new_count))) = (old, new) else {
                return Err(format!("unreadable hunk header: {line}"));
            };
            let mut hunk = Hunk {
                file: file.clone().unwrap_or_default(),
                old_lines: Vec::new(),
                new_start,
                new_lines: Vec::new(),
            };
            while hunk.old_lines.len() < old_count || hunk.new_lines.len() < new_count {
                let Some(body) = lines.next() else {
                    return Err(format!("hunk ends early: {line}"));
                };
                if let Some(text) = body.strip_prefix('-') {
                    hunk.old_lines.push(text.to_string());
                } else if let Some(text) = body.strip_prefix('+') {
                    hunk.new_lines.push(text.to_string());
                } else if !body.starts_with('\\') {
                    return Err(format!("unexpected line in hunk: {body}"));
                }
            }
            if file.is_some() {
                hunks.push(hunk);
            }
        }
    }
    Ok(hunks)
}

/// Puts the old text of `hunk` back into `head`. Refuses when `head` does not
/// hold the hunk's new text at that place. A shorter old text is padded with
/// empty lines so that later lines keep their numbers.
pub fn revert(head: &str, hunk: &Hunk) -> Result<Variant, String> {
    let lines: Vec<&str> = head.lines().collect();
    let count = hunk.new_lines.len();
    // For a pure deletion git names the line *before* the gap.
    let start = if count == 0 {
        hunk.new_start
    } else {
        hunk.new_start.saturating_sub(1)
    };
    let end = start + count;
    if lines
        .get(start..end)
        .is_none_or(|have| have != hunk.new_lines)
    {
        return Err(format!("{}:{} is not at head", hunk.file, hunk.new_start));
    }
    let mut out: Vec<&str> = lines[..start].to_vec();
    out.extend(hunk.old_lines.iter().map(String::as_str));
    out.extend(std::iter::repeat_n(
        "",
        count.saturating_sub(hunk.old_lines.len()),
    ));
    out.extend(&lines[end..]);
    let mut source = out.join("\n");
    if head.ends_with('\n') {
        source.push('\n');
    }
    let first = hunk.new_start.max(1);
    let last = first + count.saturating_sub(1);
    Ok(Variant {
        kind: Kind::Revert,
        file: hunk.file.clone(),
        first_line: first,
        last_line: last,
        name: format!("{}:{first}-{last}: put the old lines back", hunk.file),
        source,
        probe: None,
        others: Vec::new(),
        shifted: Vec::new(),
    })
}

/// `hunk` with its new text kept and blank lines added up to the old height.
fn blank(hunk: &Hunk) -> Hunk {
    let mut lines = hunk.new_lines.clone();
    lines.resize(lines.len().max(hunk.old_lines.len()), String::new());
    Hunk {
        old_lines: lines,
        ..hunk.clone()
    }
}

/// [`revert`] with its line-shift control.
pub fn revert_checked(head: &str, hunk: &Hunk) -> Result<Variant, String> {
    let mut variant = revert(head, hunk)?;
    let shifted = revert(head, &blank(hunk))?.source;
    // A blank line inside a string is not a mere shift.
    if shifted != head && same_code(head, &shifted) {
        variant.shifted.push((hunk.file.clone(), shifted));
    }
    Ok(variant)
}

/// Undoes several hunks together. Hunks that depend on each other do not build
/// alone, so this may be the only way to try the old behavior.
pub fn revert_all(
    sources: &std::collections::BTreeMap<String, String>,
    hunks: &[Hunk],
) -> Result<Option<Variant>, String> {
    // From the bottom up, so that the places above keep their numbers.
    let apply = |change: &dyn Fn(&Hunk) -> Hunk| {
        let mut files: std::collections::BTreeMap<String, String> = Default::default();
        for hunk in hunks.iter().rev() {
            let head = files.get(&hunk.file).or_else(|| sources.get(&hunk.file));
            let head = head.ok_or_else(|| format!("{}: not read", hunk.file))?;
            let source = revert(head, &change(hunk))?.source;
            files.insert(hunk.file.clone(), source);
        }
        Ok::<_, String>(files)
    };
    let mut shifted = apply(&blank)?;
    shifted.retain(|file, source| {
        sources
            .get(file)
            .is_some_and(|head| head != source && same_code(head, source))
    });
    let mut files = apply(&Hunk::clone)?.into_iter();
    Ok(files.next().map(|(file, source)| Variant {
        kind: Kind::Whole,
        file,
        first_line: 0,
        last_line: 0,
        name: "the whole change: put all old lines back".to_string(),
        source,
        probe: None,
        others: files.collect(),
        shifted: shifted.into_iter().collect(),
    }))
}

fn offset(source: &str, line: usize, column: usize) -> Option<usize> {
    let mut start = 0;
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let mut columns = text.char_indices().map(|(at, _)| at);
            return match columns.nth(column.checked_sub(1)?) {
                Some(at) => Some(start + at),
                None if text.chars().count() + 1 == column => Some(start + text.len()),
                None => None,
            };
        }
        start += text.len();
    }
    None
}

fn number(value: &Value, path: &str) -> Result<usize, String> {
    value
        .pointer(path)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("cargo-mutants record has no {path}"))
}

pub const UNKNOWN: &str = "rust_truth_unknown_name";

const MARK: &str = " /* ~ changed by cargo-mutants ~ */";

/// The lines a unified diff removes and adds, headers left out.
fn sides(diff: &str) -> (Vec<&str>, Vec<String>) {
    let body = diff.lines().skip(2);
    let mut old = Vec::new();
    let mut new = Vec::new();
    for line in body {
        if let Some(text) = line.strip_prefix('-') {
            old.push(text);
        } else if let Some(text) = line.strip_prefix('+') {
            new.push(text.replace(MARK, ""));
        }
    }
    (old, new)
}

/// Builds the variant for one `cargo mutants --list --json` record and checks
/// it against the diff cargo-mutants printed for the same record, so that a
/// misread span cannot test something else under this name.
pub fn from_mutant(head: &str, record: &Value) -> Result<Variant, String> {
    let text = |path: &str| {
        record
            .pointer(path)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("cargo-mutants record has no {path}"))
    };
    let (file, name, replacement) = (text("/file")?, text("/name")?, text("/replacement")?);
    let (l0, c0) = (
        number(record, "/span/start/line")?,
        number(record, "/span/start/column")?,
    );
    let (l1, c1) = (
        number(record, "/span/end/line")?,
        number(record, "/span/end/column")?,
    );
    let (Some(from), Some(to)) = (offset(head, l0, c0), offset(head, l1, c1)) else {
        return Err(format!("{name}: span is outside the file"));
    };
    if from > to {
        return Err(format!("{name}: span ends before it starts"));
    }
    let mut source = format!("{}{replacement}", &head[..from]);
    let removed = head[from..to].matches('\n').count();
    let added = replacement.matches('\n').count();
    let tail = &head[to..];
    let (_, want) = sides(text("/diff")?);
    let plain = format!("{source}{tail}");
    let have: Vec<&str> = plain.lines().collect();
    if let Some(line) = want
        .iter()
        .find(|w| !have.iter().any(|h| h.trim_end() == w.trim_end()))
    {
        return Err(format!("{name}: built text lacks the listed line {line:?}"));
    }
    // Compiled-out code must still parse, so an operator needs neighbours.
    let stand_in = match text("/genre")? {
        "BinaryOperator" => format!("+ {UNKNOWN} +"),
        "UnaryOperator" => format!("{UNKNOWN} + "),
        _ => UNKNOWN.to_string(),
    };
    // Keep later line numbers: the missing newlines go where the line ends.
    let line_end = tail.find('\n').unwrap_or(tail.len());
    source.push_str(&tail[..line_end]);
    source.push_str(&"\n".repeat(removed.saturating_sub(added)));
    source.push_str(&tail[line_end..]);
    Ok(Variant {
        kind: if text("/genre")? == "FnValue" {
            Kind::Body
        } else {
            Kind::Expression
        },
        file: file.to_string(),
        first_line: l0,
        last_line: l1,
        name: name.to_string(),
        source,
        probe: Some(format!("{}{stand_in}{tail}", &head[..from])),
        others: Vec::new(),
        shifted: Vec::new(),
    })
}

/// Byte ranges and first lines of statements that start on a line in
/// `lines`, as `(line, from, to)`. A statement starts after `{`, `}` or `;`.
fn statement_starts(masked: &[char], lines: &[usize]) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let (mut line, mut previous, mut fresh) = (1, '{', true);
    for (at, c) in masked.iter().enumerate() {
        if *c == '\n' {
            line += 1;
            fresh = true;
        } else if !c.is_whitespace() {
            if fresh && matches!(previous, '{' | '}' | ';') && lines.contains(&line) {
                starts.push((line, at));
            }
            fresh = false;
            previous = *c;
        }
    }
    starts
}

fn first_word(text: &[char]) -> String {
    text.iter().take_while(|c| is_ident(**c)).collect()
}

/// Words that open an item, a binding or a jump. Taking one of those out is
/// another program, not the same one with an effect missing.
/// Blocks end without a `;`, so they cannot be cut at one.
const NOT_AN_EFFECT: [&str; 27] = [
    "if",
    "for",
    "while",
    "loop",
    "match",
    "let",
    "return",
    "break",
    "continue",
    "use",
    "const",
    "static",
    "type",
    "fn",
    "pub",
    "struct",
    "enum",
    "impl",
    "mod",
    "trait",
    "extern",
    "macro_rules",
    "async",
    "unsafe",
    "else",
    "where",
    "union",
];

/// The changed statements of `lines` that end in `;`, each taken out.
pub fn deletions(file: &str, head: &str, lines: &[usize]) -> Vec<Variant> {
    let raw: Vec<char> = head.chars().collect();
    let masked: Vec<char> = mask(head).chars().collect();
    let mut variants = Vec::new();
    for (line, from) in statement_starts(&masked, lines) {
        let opens = masked[from];
        if !(is_ident(opens) || opens == '*')
            || NOT_AN_EFFECT.contains(&first_word(&masked[from..]).as_str())
        {
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        let mut closed = false;
        for (at, c) in masked.iter().enumerate().skip(from) {
            // `name! { .. }` also ends without a `;`. What follows a closing
            // brace tells whether the statement goes on.
            if closed && !c.is_whitespace() {
                if !matches!(c, ';' | '.' | '?' | ')' | ']' | '}' | ',') {
                    break;
                }
                closed = false;
            }
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => {
                    depth -= 1;
                    closed = depth == 0 && *c == '}';
                }
                ';' if depth == 0 => {
                    end = Some(at + 1);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let removed = &raw[from..end];
        let height = removed.iter().filter(|c| **c == '\n').count();
        let mut source: String = raw[..from].iter().collect();
        source.push_str(&"\n".repeat(height));
        source.extend(&raw[end..]);
        let mut shown = removed.iter().collect::<String>();
        shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        if shown.chars().count() > 80 {
            shown = shown.chars().take(77).chain("...".chars()).collect();
        }
        variants.push(Variant {
            kind: Kind::Deletion,
            file: file.to_string(),
            first_line: line,
            last_line: line + height,
            name: format!("{file}:{line}: take out `{shown}`"),
            source,
            probe: None,
            others: Vec::new(),
            shifted: Vec::new(),
        });
    }
    variants
}

/// `head` with a numbered panic before every statement that starts on one of
/// `lines`, and those lines. A documentation test that prints a number runs
/// that line.
pub fn with_alarms(head: &str, lines: &[usize]) -> (String, Vec<usize>) {
    let masked: Vec<char> = mask(head).chars().collect();
    let items = [
        "fn",
        "pub",
        "use",
        "impl",
        "struct",
        "enum",
        "mod",
        "trait",
        "type",
        "const",
        "static",
        "extern",
        "macro_rules",
        "async",
        "unsafe",
        "else",
        "union",
    ];
    let starts: Vec<(usize, usize)> = statement_starts(&masked, lines)
        .into_iter()
        .filter(|(_, at)| {
            (is_ident(masked[*at]) || matches!(masked[*at], '*' | '(' | '&' | '!'))
                && !items.contains(&first_word(&masked[*at..]).as_str())
        })
        .collect();
    let mut out = String::with_capacity(head.len());
    for (at, c) in head.chars().enumerate() {
        if let Some((line, _)) = starts.iter().find(|(_, start)| *start == at) {
            out.push_str(&format!(
                "if true {{ ::core::panic!(\"{ALARM}{line}.\"); }} "
            ));
        }
        out.push(c);
    }
    (out, starts.into_iter().map(|(line, _)| line).collect())
}

/// Examples that expect a panic, turned into ordinary ones.
pub fn without_should_panic(text: &str) -> String {
    let fence = |line: &str| line.contains("```") || line.contains("~~~");
    text.split_inclusive('\n')
        .map(|line| {
            if fence(line) {
                line.replace("should_panic", "rust")
            } else {
                line.to_string()
            }
        })
        .collect()
}

pub const ALARM: &str = "rust-truth ran line ";

/// Blanks comments, strings and character literals, keeping line breaks.
fn mask(source: &str) -> String {
    lex(source, ' ')
}

/// One character per source character: `s` inside a string or character
/// literal, something else elsewhere.
fn mask_kind(source: &str) -> String {
    // Outside literals the text is replaced too, so that a source `s` cannot
    // pass for the mark.
    let marked = lex(source, '\u{2}');
    marked
        .chars()
        .map(|c| if c == '\u{2}' { 's' } else { '.' })
        .collect()
}

/// `source` with comments blanked and literal contents replaced by `literal`.
/// Line breaks stay in place when `literal` is a space.
fn lex(source: &str, literal: char) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let blank = |out: &mut String, c: char| out.push(if c == '\n' { '\n' } else { ' ' });
    let lit = |out: &mut String, c: char| {
        out.push(if c == '\n' && literal == ' ' {
            '\n'
        } else {
            literal
        });
    };
    while let Some(&c) = chars.get(i) {
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while chars.get(i).is_some_and(|c| *c != '\n') {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0usize;
            while let Some(&c) = chars.get(i) {
                let pair = (c, chars.get(i + 1).copied());
                let step = match pair {
                    ('/', Some('*')) => {
                        depth += 1;
                        2
                    }
                    ('*', Some('/')) => {
                        depth -= 1;
                        2
                    }
                    _ => 1,
                };
                for _ in 0..step {
                    if let Some(&c) = chars.get(i) {
                        blank(&mut out, c);
                    }
                    i += 1;
                }
                if depth == 0 {
                    break;
                }
            }
        } else if c == 'r' && matches!(next, Some('"' | '#')) && starts_literal(&chars[..i]) {
            let hashes = chars[i + 1..].iter().take_while(|c| **c == '#').count();
            if chars.get(i + 1 + hashes) != Some(&'"') {
                out.push(c);
                i += 1;
                continue;
            }
            for _ in 0..hashes + 2 {
                out.push(literal);
            }
            i += hashes + 2;
            while let Some(&c) = chars.get(i) {
                lit(&mut out, c);
                i += 1;
                let tail = chars[i..].iter().take(hashes);
                if c == '"' && tail.clone().count() == hashes && tail.clone().all(|c| *c == '#') {
                    for _ in 0..hashes {
                        out.push(literal);
                    }
                    i += hashes;
                    break;
                }
            }
        } else if c == '"' {
            out.push(literal);
            i += 1;
            while let Some(&c) = chars.get(i) {
                lit(&mut out, c);
                i += 1;
                if c == '\\' {
                    if let Some(&c) = chars.get(i) {
                        lit(&mut out, c);
                    }
                    i += 1;
                } else if c == '"' {
                    break;
                }
            }
        } else if c == '\'' && (next == Some('\\') || chars.get(i + 2) == Some(&'\'')) {
            out.push(literal);
            i += 1;
            while let Some(&c) = chars.get(i) {
                out.push(literal);
                i += if c == '\\' { 2 } else { 1 };
                if c == '\\' {
                    out.push(literal);
                } else if c == '\'' {
                    break;
                }
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Whether an `r` after `before` can open a raw string: alone, or after the
/// `b` or `c` of a byte or C string.
fn starts_literal(before: &[char]) -> bool {
    let word: Vec<char> = before
        .iter()
        .rev()
        .take_while(|c| is_ident(**c))
        .copied()
        .collect();
    word.is_empty() || word == ['b'] || word == ['c']
}

/// Whether two texts hold the same code once comments and spacing are gone.
/// String and character contents count as code.
pub fn same_code(a: &str, b: &str) -> bool {
    let code = |source: &str| -> Vec<char> {
        let masked: Vec<char> = mask_comments(source).chars().collect();
        let mut out = Vec::new();
        for (i, c) in masked.iter().enumerate() {
            let between_words = |i: usize| {
                let left = masked[..i].iter().rev().find(|c| !c.is_whitespace());
                let right = masked[i..].iter().find(|c| !c.is_whitespace());
                left.is_some_and(|c| is_ident(*c)) && right.is_some_and(|c| is_ident(*c))
            };
            if !c.is_whitespace() {
                out.push(*c);
            } else if out.last() != Some(&' ') && between_words(i) {
                out.push(' ');
            }
        }
        out
    };
    code(a) == code(b)
}

/// `source` with comments blanked and everything else kept, except that
/// spacing inside strings is marked so that it still counts.
fn mask_comments(source: &str) -> String {
    let blanked = mask(source);
    source
        .chars()
        .zip(blanked.chars())
        .zip(mask_kind(source).chars())
        .map(|((raw, masked), kind)| match kind {
            's' if raw.is_whitespace() => '\u{1}',
            's' => raw,
            _ => masked,
        })
        .collect()
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Line ranges of `#[cfg(test)]` items with a body. A `#[test]` function
/// outside such a module is covered too.
pub fn test_ranges(source: &str) -> Vec<(usize, usize)> {
    let masked = mask(source);
    let lines: Vec<&str> = masked.lines().collect();
    let mut ranges = Vec::new();
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        let compact: String = line.split_whitespace().collect();
        let marker = compact.starts_with("#[cfg(test)]")
            || compact.starts_with("#[cfg(all(test")
            || compact.starts_with("#[test]");
        if !marker {
            index += 1;
            continue;
        }
        let first = index + 1;
        let mut depth = 0usize;
        let mut opened = false;
        'item: while let Some(line) = lines.get(index) {
            for c in line.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth = depth.saturating_sub(1),
                    ';' if !opened => break 'item,
                    _ => {}
                }
                if opened && depth == 0 {
                    break 'item;
                }
            }
            index += 1;
        }
        index += 1;
        ranges.push((first, index));
    }
    ranges
}

/// Whether the function that holds `line` is a `const fn`.
pub fn in_const_fn(source: &str, line: usize) -> bool {
    let masked = mask(source);
    let above: Vec<&str> = masked.lines().take(line).collect();
    // `fn` with a name after it; a pointer type such as `fn(u8)` has none.
    let before_name = |text: &str| -> Option<String> {
        let (at, _) = text.match_indices("fn").find(|(at, _)| {
            let alone = !text[..*at].ends_with(is_ident);
            let rest = &text[at + 2..];
            alone
                && rest.starts_with(char::is_whitespace)
                && rest.trim_start().starts_with(is_ident)
        })?;
        Some(text[..at].to_string())
    };
    let header = above.iter().rev().find_map(|text| before_name(text));
    header.is_some_and(|text| text.split(|c| !is_ident(c)).any(|word| word == "const"))
}

/// Puts small edits first and takes the files in turn, so that neither guessed
/// function bodies nor one long generated file uses up the time.
pub fn in_order(variants: Vec<Variant>) -> Vec<Variant> {
    let rank = |v: &Variant| match v.kind {
        Kind::Whole => 0,
        Kind::Expression | Kind::Deletion => 1,
        Kind::Revert => 2,
        Kind::Body => 3,
    };
    let mut turns: std::collections::BTreeMap<(usize, String), usize> = Default::default();
    let mut keyed: Vec<((usize, usize), Variant)> = variants
        .into_iter()
        .map(|v| {
            let turn = turns.entry((rank(&v), v.file.clone())).or_default();
            *turn += 1;
            ((rank(&v), *turn), v)
        })
        .collect();
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, v)| v).collect()
}

/// Whether a path holds tests, benches, examples or a build script rather
/// than shipped code.
pub fn is_support_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let file = parts.pop().unwrap_or_default();
    parts
        .iter()
        .any(|p| matches!(*p, "tests" | "test" | "benches" | "examples" | "fuzz"))
        || matches!(file, "tests.rs" | "test.rs" | "build.rs")
        || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
        @@ -2 +2,2 @@ fn f\n-    x > 1\n+    let y = x;\n+    y >= 1\n@@ -5,1 +5,0 @@\n-// gone\n";
    const HEAD: &str = "fn f(x: u8) -> bool {\n    let y = x;\n    y >= 1\n}\n\nfn g() {}\n";

    #[test]
    fn reverting_a_hunk_restores_old_text_and_keeps_line_numbers() -> Result<(), String> {
        let hunks = parse_hunks(DIFF)?;
        assert_eq!(hunks.len(), 2);
        let variant = revert(HEAD, &hunks[0])?;
        assert_eq!(
            variant.source,
            "fn f(x: u8) -> bool {\n    x > 1\n\n}\n\nfn g() {}\n"
        );
        assert_eq!((variant.first_line, variant.last_line), (2, 3));
        let variant = revert(HEAD, &hunks[1])?;
        assert_eq!(variant.source.lines().nth(5), Some("// gone"));
        Ok(())
    }

    #[test]
    fn undoing_everything_equals_the_old_file() -> Result<(), String> {
        let sources = [("src/a.rs".to_string(), HEAD.to_string())].into();
        let all = revert_all(&sources, &parse_hunks(DIFF)?)?.ok_or("no variant")?;
        // The padding line keeps numbers; the old comment comes back.
        assert_eq!(
            all.source,
            "fn f(x: u8) -> bool {\n    x > 1\n\n}\n\n// gone\nfn g() {}\n"
        );
        assert!(all.others.is_empty());
        Ok(())
    }

    #[test]
    fn a_hunk_that_is_not_at_head_is_refused() -> Result<(), String> {
        let hunks = parse_hunks(DIFF)?;
        assert!(revert(&HEAD.replace(">=", ">"), &hunks[0]).is_err());
        Ok(())
    }

    fn record(replacement: &str, listed: &str) -> Value {
        json!({
            "file": "src/a.rs", "name": "n", "genre": "BinaryOperator",
            "replacement": replacement,
            "span": {"start": {"line": 3, "column": 7}, "end": {"line": 3, "column": 9}},
            "diff": format!("--- src/a.rs\n+++ n\n@@ -1,3 +1,3 @@\n-    y >= 1\n+    y {listed}{MARK} 1\n"),
        })
    }

    #[test]
    fn a_mutant_changes_exactly_its_span() -> Result<(), String> {
        let variant = from_mutant(HEAD, &record("<", "<"))?;
        assert_eq!(variant.source, HEAD.replace(">=", "<"));
        assert_eq!(variant.kind, Kind::Expression);
        let probe = HEAD.replace(">=", "+ rust_truth_unknown_name +");
        assert_eq!(variant.probe, Some(probe));
        Ok(())
    }

    #[test]
    fn a_mutant_whose_span_disagrees_with_its_listed_diff_is_refused() {
        assert!(from_mutant(HEAD, &record("<", "==")).is_err());
    }

    #[test]
    fn a_multi_line_body_mutant_keeps_later_line_numbers() -> Result<(), String> {
        let record = json!({
            "file": "src/a.rs", "name": "n", "genre": "FnValue", "replacement": "true",
            "span": {"start": {"line": 2, "column": 5}, "end": {"line": 3, "column": 11}},
            "diff": format!("--- a\n+++ n\n@@ -1 +1 @@\n-    let y = x;\n-    y >= 1\n+    true{MARK}\n"),
        });
        let variant = from_mutant(HEAD, &record)?;
        assert_eq!(variant.kind, Kind::Body);
        assert_eq!(variant.source.lines().nth(5), Some("fn g() {}"));
        Ok(())
    }

    #[test]
    fn finds_test_items_past_braces_in_strings_and_lifetimes() {
        let source = "fn f<'a>(x: &'a str) -> char { '}' }\n\
            const S: &str = r#\"{ \"#;\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
            fn t() { assert_eq!(\"}\", \"}\"); }\n}\nfn g() {}\n";
        assert_eq!(test_ranges(source), vec![(3, 7)]);
    }

    #[test]
    fn a_test_only_import_covers_only_itself() {
        assert_eq!(
            test_ranges("#[cfg(test)]\nuse a::b;\nfn f() {}\n"),
            vec![(1, 2)]
        );
    }

    #[test]
    fn same_code_ignores_comments_and_layout_but_not_strings() {
        assert!(same_code("a( b ) // x\n", "a(b) /* y */"));
        assert!(same_code("let s = 1;", "let   s = 1;"));
        assert!(!same_code("let s = 1;", "lets = 1;"));
        assert!(!same_code("f(\"a b\")", "f(\"ab\")"));
        assert!(!same_code("f(\"// a\")", "f(\"// b\")"));
    }

    #[test]
    fn takes_out_effects_but_not_bindings_jumps_or_values() {
        let head = "fn f(v: &mut V) -> u8 {\n    let a = 1;\n    v.push(\n        \";\",\n    \
            );\n    *v = 2;\n    return a;\n}\n";
        let made = deletions("a.rs", head, &[2, 3, 4, 5, 6, 7]);
        let places: Vec<(usize, usize)> =
            made.iter().map(|v| (v.first_line, v.last_line)).collect();
        assert_eq!(places, vec![(3, 5), (6, 6)]);
        assert_eq!(
            made[0].source,
            head.replace("v.push(\n        \";\",\n    );", "\n\n")
        );
        assert!(deletions("a.rs", head, &[1]).is_empty());
    }

    #[test]
    fn a_block_does_not_take_the_next_statement_with_it() {
        let head = "fn f(v: &mut V) {\n    if v.full() { return; }\n    v.push(1);\n    \
            log! { x }\n    v.push(2);\n    v.each(|x| { x }).run();\n}\n";
        let made = deletions("a.rs", head, &[2, 3, 4, 5, 6]);
        let lines: Vec<usize> = made.iter().map(|v| v.first_line).collect();
        assert_eq!(lines, [3, 5, 6]);
    }

    #[test]
    fn a_raw_byte_string_ends_where_it_ends() {
        let source = "const S: &[u8] = br\"\\\";\n#[cfg(test)]\nmod tests {\n}\nfn f() {}\n";
        assert_eq!(test_ranges(source), vec![(2, 4)]);
    }

    #[test]
    fn a_longer_old_text_has_a_control_that_moves_the_same_lines() -> Result<(), String> {
        let mut hunk = parse_hunks(DIFF)?.remove(0);
        assert!(revert_checked(HEAD, &hunk)?.shifted.is_empty());
        hunk.old_lines = vec!["    a();".into(), "    b();".into(), "    c()".into()];
        let made = revert_checked(HEAD, &hunk)?;
        let (_, control) = made.shifted.first().ok_or("no control")?;
        assert_eq!(control.lines().count(), made.source.lines().count());
        assert!(same_code(control, HEAD));
        Ok(())
    }

    #[test]
    fn a_diff_with_unknown_prefixes_is_refused() {
        assert!(parse_hunks(&DIFF.replace("+++ b/", "+++ ")).is_err());
    }

    #[test]
    fn knows_a_const_fn_from_a_const_beside_a_fn() {
        let source = "pub const unsafe fn a() {\n    x\n}\nconst C: u8 = 1;\nfn b() {\n    x\n}\n";
        let inside: Vec<bool> = [2, 6].iter().map(|l| in_const_fn(source, *l)).collect();
        assert_eq!(inside, [true, false]);
        let pointer = "pub const fn a(\n    _: fn(),\n    x: u8,\n) -> u8 {\n    x\n}\n";
        assert!(in_const_fn(pointer, 5));
    }

    #[test]
    fn a_blank_line_inside_a_string_is_no_shift() -> Result<(), String> {
        let head = "const A: &str = r\"x\ny\";\nfn f() {}\n";
        let hunk = Hunk {
            file: "a.rs".to_string(),
            old_lines: vec![String::new()],
            new_start: 1,
            new_lines: Vec::new(),
        };
        assert!(revert_checked(head, &hunk)?.shifted.is_empty());
        let sources = [("a.rs".to_string(), head.to_string())].into();
        let all = revert_all(&sources, std::slice::from_ref(&hunk))?;
        assert!(all.is_some_and(|v| v.shifted.is_empty()));
        // The same between two items only moves lines.
        let hunk = Hunk {
            new_start: 2,
            ..hunk
        };
        assert_eq!(revert_checked(head, &hunk)?.shifted.len(), 1);
        Ok(())
    }

    #[test]
    fn a_struct_field_is_not_a_statement() {
        let head = "fn f() -> S {\n    S {\n        a: g(),\n    };\n}\n";
        assert!(deletions("a.rs", head, &[3]).is_empty());
    }

    #[test]
    fn alarms_go_before_statements_only() {
        let head = "fn f() -> u8 {\n    let a = g()\n        .h();\n    a\n}\n";
        let (source, lines) = with_alarms(head, &[1, 2, 3, 4, 5]);
        assert_eq!(lines, vec![2, 4]);
        assert!(source.contains("ran line 2.\"); } let a"), "{source}");
        assert_eq!(source.lines().count(), head.lines().count());
    }

    #[test]
    fn a_long_file_does_not_hold_up_a_short_one() {
        let make = |kind, file: &str, line| Variant {
            kind,
            file: file.to_string(),
            first_line: line,
            last_line: line,
            name: String::new(),
            source: String::new(),
            probe: None,
            others: Vec::new(),
            shifted: Vec::new(),
        };
        let order = in_order(vec![
            make(Kind::Body, "a", 1),
            make(Kind::Expression, "a", 2),
            make(Kind::Expression, "a", 3),
            make(Kind::Deletion, "b", 9),
        ]);
        let lines: Vec<usize> = order.iter().map(|v| v.first_line).collect();
        assert_eq!(lines, [2, 9, 3, 1]);
    }

    #[test]
    fn support_paths() {
        assert!(is_support_path("tests/it.rs"));
        assert!(is_support_path("a/src/x_tests.rs"));
        assert!(!is_support_path("src/testing_kit.rs"));
    }
}
