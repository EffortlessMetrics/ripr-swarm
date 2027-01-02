//! What a strong assertion on a method-result local must read to observe the
//! changed sink (#17865, RIPR-SPEC-0238).
//!
//! A test that binds `response = View().headers_for(500)` and asserts on
//! `response` observes the method's output only through the part of it the
//! assertion reads. `response["Content-Type"]` does not observe a changed
//! `headers["Cache-Control"] = ...` store. This module answers three narrow
//! questions and refuses whatever it cannot read statically:
//!
//! - which keys or attributes the changed line can write into the result
//!   ([`changed_result_selectors`]);
//! - whether an assertion reads the whole local or one of those selectors
//!   ([`oracle_reads_result_local`]);
//! - whether the local can change between the bind and the assertion, or the
//!   assertion can be skipped ([`result_local_mutated`],
//!   [`assertion_runs_after_bind`]).

use super::discriminators::top_level_python_segments;
use super::guard_activation::leading_whitespace;
use super::related_tests::{is_python_identifier_char, python_text_hides_code};
use super::sink_alignment::blank_quoted_strings;
use super::{PythonOwner, PythonTest};

mod nested;

/// Calls that change a container or object in place.
const MUTATING_METHODS: [&str; 17] = [
    "append",
    "add",
    "clear",
    "discard",
    "extend",
    "insert",
    "pop",
    "popitem",
    "remove",
    "reverse",
    "setdefault",
    "sort",
    "update",
    "__setitem__",
    "__delitem__",
    "__setattr__",
    "__delattr__",
];

const AUGMENTED_OPERATORS: [&str; 12] = [
    "+=", "-=", "*=", "/=", "//=", "%=", "**=", "|=", "&=", "^=", ">>=", "<<=",
];

/// The keys and attributes the changed line can write into the owner's
/// result. The changed line's own stores, dict keys and keyword arguments
/// come first, only those whose written value changed when the old line is
/// known. A line that stores none of them (a changed condition) writes
/// through the stores after it in the owner body. `None` when neither names
/// one: an assertion then observes the change only by reading the whole
/// result.
pub(super) fn changed_result_selectors(
    owner_source: Option<&str>,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<Vec<String>> {
    // Keys come from the typed selector reader, never from the dict-literal
    // reader, which drops quotes: `0x10` and `"0x10"`, or `0` and `"0"`, must
    // stay distinct keys (#18730 review).
    // The brackets still open where the line starts: a key inside a nested
    // display or a keyword of a nested call writes into another selector's
    // value, not into the result (#18920 review).
    let start_nesting = owner_source
        .map(|source| nesting_before(source, owner.start_line, line))
        .unwrap_or_default();
    // #18735: a list literal the owner returns as written names its changed
    // elements by index. Any other list keeps the whole-result reading below.
    if start_nesting.is_empty()
        && let Some(source) = owner_source
        && let Some(selectors) =
            returned_list_index_selectors(source, owner, line, line_text, old_line_text)
    {
        return Some(selectors);
    }
    let mut selectors = match old_line_text {
        Some(old) => changed_line_selectors(line_text, old, &start_nesting),
        None => line_selectors_in(line_text, &start_nesting),
    };
    // #19801: a key the changed line writes and a later write replaces (a
    // duplicate key later in the same display, or a later plain store into
    // the same name before any exit) never reaches the result. When every
    // key is replaced, the empty list says the change writes nothing an
    // assertion can read.
    let replaced = match owner_source {
        Some(source) if !selectors.is_empty() => replaced_later(
            source,
            owner,
            line,
            line_text,
            old_line_text,
            &start_nesting,
        ),
        _ => Vec::new(),
    };
    selectors.retain(|selector| !replaced.contains(selector));
    // Members the changed line re-values inside a selected dict or keyword
    // call, so a read below a selector names which member it is (#19685).
    if let Some(old) = old_line_text {
        let new_values = stored_values(line_text, &start_nesting);
        let old_values = stored_values(old, &start_nesting);
        let mut paths = Vec::new();
        for selector in &selectors {
            if let (Some(new_value), Some(old_value)) = (
                first_value(&new_values, selector),
                first_value(&old_values, selector),
            ) {
                nested::push_changed_member_paths(selector, new_value, old_value, &mut paths);
            }
        }
        push_unique(&mut selectors, paths);
    }
    if !replaced.is_empty() {
        return Some(selectors);
    }
    // A changed line that stores nothing writes through later stores only
    // when they depend on it (#18730 review): a changed condition through the
    // stores its own branches hold, and a changed `name = ...` through a later
    // store whose written value names `name` or the branches of a later
    // condition that names it. A store after the branches, or one whose value
    // does not read the changed name, runs the same on every path.
    if selectors.is_empty()
        && let Some(source) = owner_source
    {
        let mut nesting = scan_line(line_text, &start_nesting).1;
        let may_write_selectors = owner_writes_selectors(source, owner);
        let later: Vec<ScannedLaterLine<'_>> = source
            .lines()
            .enumerate()
            .skip(line)
            .take_while(|(index, _)| *index < owner.end_line)
            .map(|(_, text)| {
                let at_start = nesting.clone();
                let (writes, next) = scan_line(text, &at_start);
                nesting = next;
                ScannedLaterLine {
                    text,
                    at_start,
                    writes: if may_write_selectors {
                        writes
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect();
        // One `(text, nesting)` row per owner line; slice suffixes without
        // re-cloning nesting on every inner-loop iteration (#18735).
        let later_lines: Vec<(&str, Nesting)> = later
            .iter()
            .map(|line| (line.text, line.at_start.clone()))
            .collect();
        if is_condition_line(line_text) {
            push_unique(&mut selectors, branch_selectors(line_text, &later_lines));
        } else if let Some(name) = assigned_name(line_text) {
            let depth = indentation(line_text);
            for (offset, later_line) in later.iter().enumerate() {
                let text = later_line.text;
                // #18742: a later plain rebinding at the same or an outer
                // depth replaces the changed value; nothing after it reads it.
                // A rebinding that reads the name (`code = int(code)`)
                // carries the changed value forward, so the scan goes on.
                if assigned_name(text) == Some(name)
                    && indentation(text) <= depth
                    && !text.split_once('=').is_some_and(|(_, value)| {
                        super::module_constants::mentions_identifier(value, name)
                    })
                {
                    break;
                }
                if indentation(text) == depth && !is_condition_line(text) {
                    let overwritten = line_selectors_in(text, &later_line.at_start);
                    selectors.retain(|selector| !overwritten.contains(selector));
                }
                if is_condition_line(text)
                    && super::module_constants::mentions_identifier(text, name)
                {
                    push_unique(
                        &mut selectors,
                        branch_selectors(text, &later_lines[offset + 1..]),
                    );
                }
                for (selector, wrapped) in selectors_whose_value_reads_name_from_writes(
                    &later_line.writes,
                    &later_lines[offset + 1..],
                    name,
                ) {
                    // A wrapped store that a later plain store into the same
                    // key replaces before any exit never reaches the result
                    // (#19881 review), by the same scan that drops a replaced
                    // key of the changed line itself.
                    if wrapped
                        && replaced_later(
                            source,
                            owner,
                            line + offset + 1,
                            text,
                            None,
                            &later_line.at_start,
                        )
                        .contains(&selector)
                    {
                        continue;
                    }
                    if !selectors.contains(&selector) {
                        selectors.push(selector);
                    }
                }
            }
        }
    }
    (!selectors.is_empty()).then_some(selectors)
}

/// The keys the changed line writes that a later write replaces before the
/// owner can return them (#19801):
///
/// - a key the changed line writes more than once, when its last value is
///   the same in the old and new line (`{'k': [7, 8], 'k': [1]}`);
/// - a later key of the same display, when the changed line starts inside a
///   display that stays open;
/// - a later plain `name[KEY] = value` or `name.attr = value` store into the
///   name the changed statement builds or stores into, at a depth that runs
///   on every path after it, whose value does not read that name.
///
/// The scan stops at the first `return`, `raise`, `yield`, `break` or
/// `continue`, and at any other use of the name (an alias or a call could
/// keep the earlier value), so a store that some path skips never replaces.
fn replaced_later(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    start_nesting: &Nesting,
) -> Vec<String> {
    let mut replaced = Vec::new();
    // An assignment expression on the changed line can carry the changed
    // value into a later entry whose text is the same in both versions
    // (`{'k': (v := [7, 8]), 'k': v}`), so its later entries replace
    // nothing (#19808 review).
    let walrus = line_text.contains(":=");
    if let Some(old) = old_line_text.filter(|_| !walrus) {
        let new = scan_line(line_text, start_nesting).0;
        let old = scan_line(old, start_nesting).0;
        let last = |writes: &[(String, String)], key: &str| {
            writes
                .iter()
                .rev()
                .find(|(selector, _)| selector == key)
                .map(|(_, value)| value.clone())
        };
        for (selector, _) in &new {
            if new.iter().filter(|(key, _)| key == selector).count() > 1
                && last(&new, selector).is_some()
                && last(&new, selector) == last(&old, selector)
            {
                push_unique(&mut replaced, vec![selector.clone()]);
            }
        }
    }
    // The statement the changed line belongs to: the last line at or before
    // it that starts outside every bracket.
    let mut nesting = Nesting::new();
    let mut statement = line_text;
    for text in source
        .lines()
        .take(line.saturating_sub(1))
        .skip(owner.start_line.saturating_sub(1))
    {
        if nesting.is_empty() {
            statement = text;
        }
        nesting = scan_line(text, &nesting).1;
    }
    if start_nesting.is_empty() {
        statement = line_text;
    }
    // A `try` or `with` around the changed statement can catch an exception
    // raised before a later store and still return the earlier value, so no
    // later store replaces it (#19808 review).
    // A later store also replaces nothing when the changed line binds a
    // name with `:=` (the store may write that name back), or when a
    // multi-line string in the owner makes physical lines unreliable as
    // statements (#19808 review). Later entries of the same display still
    // replace.
    let stores_replace = !walrus
        && !enclosed_by_try_or_with(source, owner, line, indentation(statement))
        && !spans_multiline_string(source, owner);
    let base = statement_base(statement).filter(|_| stores_replace);
    let mut min_depth = indentation(statement);
    let mut in_display = !start_nesting.is_empty() && !walrus;
    let mut at_start = scan_line(line_text, start_nesting).1;
    for text in source.lines().take(owner.end_line).skip(line) {
        let starts = at_start.clone();
        at_start = scan_line(text, &starts).1;
        if starts.len() < start_nesting.len() {
            in_display = false;
        }
        if in_display && starts == *start_nesting {
            push_unique(&mut replaced, line_selectors_in(text, &starts));
            continue;
        }
        let code = text.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        if !starts.is_empty() {
            // A continuation line of a later statement may use the name
            // (`out = dict(\n    r,\n)`), which can keep the earlier value
            // (#19808 review).
            if base.is_some_and(|base| super::module_constants::mentions_identifier(text, base)) {
                break;
            }
            continue;
        }
        in_display = false;
        // An exit anywhere on the line, including an inline suite such as
        // `if stop: break`, ends the scan (#19808 review).
        let (_, blank) = code_and_blank(text);
        if ["return", "raise", "yield", "break", "continue"]
            .iter()
            .any(|word| super::module_constants::mentions_identifier(&blank, word))
        {
            break;
        }
        min_depth = min_depth.min(indentation(text));
        let Some(base) = base else {
            continue;
        };
        match plain_store(text, base) {
            Some(selector) if indentation(text) <= min_depth => {
                push_unique(&mut replaced, vec![selector]);
            }
            Some(_) => {}
            None if super::module_constants::mentions_identifier(text, base) => break,
            None => {}
        }
    }
    replaced
}

/// Whether a triple-quoted string in the owner spans lines: a line holding
/// an odd number of triple quotes opens or closes one.
fn spans_multiline_string(source: &str, owner: &PythonOwner) -> bool {
    source
        .lines()
        .take(owner.end_line)
        .skip(owner.start_line.saturating_sub(1))
        .any(|text| (text.matches("\"\"\"").count() + text.matches("'''").count()) % 2 == 1)
}

/// Whether a `try:` or `with` block encloses the statement at `line` with
/// indentation `depth`, walking up the owner's enclosing headers.
fn enclosed_by_try_or_with(source: &str, owner: &PythonOwner, line: usize, depth: usize) -> bool {
    let mut current = depth;
    let before: Vec<&str> = source
        .lines()
        .take(line.saturating_sub(1))
        .skip(owner.start_line)
        .collect();
    for text in before.iter().rev() {
        let code = text.trim_start();
        if code.is_empty() || code.starts_with('#') || indentation(text) > current {
            continue;
        }
        current = indentation(text);
        let header = code.strip_prefix("async ").map_or(code, str::trim_start);
        if ["try", "with"].iter().any(|word| {
            header
                .strip_prefix(word)
                .is_some_and(|rest| !rest.starts_with(is_python_identifier_char))
        }) {
            return true;
        }
    }
    false
}

/// The name a statement builds (`name = ...`) or stores into (`name[K] =
/// ...`, `name.attr = ...`).
fn statement_base(statement: &str) -> Option<&str> {
    if let Some(name) = assigned_name(statement) {
        return Some(name);
    }
    let code = statement.trim_start();
    let len = code
        .chars()
        .take_while(|ch| is_python_identifier_char(*ch))
        .map(char::len_utf8)
        .sum::<usize>();
    let name = &code[..len];
    (is_plain_name(name) && code[len..].starts_with(['[', '.'])).then_some(name)
}

/// The key of a whole-line `base[KEY] = value` or `base.attr = value` store
/// whose value does not read `base`. Augmented stores read the old value.
fn plain_store(line: &str, base: &str) -> Option<String> {
    let (code, blank) = code_and_blank(line);
    let start = blank.len() - blank.trim_start().len();
    let rest = blank[start..].strip_prefix(base)?;
    let after = start + base.len();
    let (selector, value_at) = if rest.starts_with('[') {
        let close = closing_bracket(&blank, after)?;
        (literal_key(&code[after + 1..close])?, close + 1)
    } else {
        let name = rest.strip_prefix('.')?;
        let len = name
            .chars()
            .take_while(|ch| is_python_identifier_char(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        if len == 0 {
            return None;
        }
        (attribute_selector(&name[..len]), after + 1 + len)
    };
    let value = blank[value_at..].trim_start().strip_prefix('=')?;
    // The whole value must sit on this line: a value that continues (an open
    // bracket or a trailing backslash) may read `base` further down. The
    // read check uses the unblanked text, since an f-string interpolation
    // (`f"{r['k']}"`) reads `base` inside quotes (#19808 review).
    // A triple-quoted string may also continue past the line.
    let continues = !scan_line(code, &Nesting::new()).1.is_empty()
        || code.trim_end().ends_with('\\')
        || line.contains("\"\"\"")
        || line.contains("'''");
    if selector.is_empty()
        || value.starts_with('=')
        || continues
        || super::module_constants::mentions_identifier(&code[value_at..], base)
    {
        return None;
    }
    Some(selector)
}

/// The selectors stored inside the branches of the condition `header`
/// (its `elif` and `else` branches included), from the lines after it.
fn branch_selectors(header: &str, after: &[(&str, Nesting)]) -> Vec<String> {
    let indent = indentation(header);
    let after = after_condition_header(header, after, indent);
    let mut selectors = Vec::new();
    for (text, at_start) in after {
        let code = text.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let depth = indentation(text);
        let next_branch = depth == indent
            && (code.starts_with("elif ")
                || code.starts_with("else:")
                || code.starts_with("else "));
        if depth <= indent && !next_branch {
            break;
        }
        push_unique(&mut selectors, line_selectors_in(text, at_start));
    }
    // #18742: a store at the header's own depth after the branches runs on
    // every path, so it overwrites whatever the branches stored there.
    for (text, at_start) in after {
        let code = text.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let depth = indentation(text);
        if depth < indent {
            break;
        }
        if depth > indent {
            continue;
        }
        if code.starts_with("elif ") || code.starts_with("else:") || code.starts_with("else ") {
            continue;
        }
        if is_condition_line(text) || code.ends_with(':') {
            continue;
        }
        let overwritten = line_selectors_in(text, at_start);
        selectors.retain(|selector| !overwritten.contains(selector));
    }
    selectors
}

/// Lines after a compound condition header, skipping header continuations
/// (`if (status >= 500` / `):`, #19558).
fn after_condition_header<'a>(
    header: &str,
    after: &'a [(&str, Nesting)],
    indent: usize,
) -> &'a [(&'a str, Nesting)] {
    if condition_header_suite(header).is_some() {
        return after;
    }
    let mut bracket_depth = header_line_trailing_depth(header);
    let mut index = 0usize;
    while index < after.len() {
        let (text, _) = after[index];
        let code = text.trim_start();
        if code.is_empty() || code.starts_with('#') {
            index += 1;
            continue;
        }
        let line_indent = indentation(text);
        if line_indent < indent {
            break;
        }
        if line_indent == indent
            && (code.starts_with("elif ") || code.starts_with("else:") || code.starts_with("else "))
        {
            break;
        }
        index += 1;
        match scan_compound_header_line(text, bracket_depth) {
            Some(CompoundHeaderLine::Suite(_)) => break,
            Some(CompoundHeaderLine::Incomplete(new_depth)) => bracket_depth = new_depth,
            None => {}
        }
    }
    &after[index..]
}

/// How one physical line advances a compound header continued from a prior depth.
enum CompoundHeaderLine<'a> {
    Suite(&'a str),
    Incomplete(usize),
}

/// Text after a compound header's top-level `:`, or `None` when the header
/// continues on a later line (same reading as `guard_activation::inline_suite`).
pub(super) fn condition_header_suite(line: &str) -> Option<&str> {
    match scan_compound_header_line(line, 0) {
        Some(CompoundHeaderLine::Suite(suite)) => {
            let suite = suite.trim();
            Some(if suite.starts_with('#') { "" } else { suite })
        }
        _ => None,
    }
}

/// Bracket depth left on a header line that does not close with `:` at depth 0.
fn header_line_trailing_depth(line: &str) -> usize {
    match scan_compound_header_line(line, 0) {
        Some(CompoundHeaderLine::Incomplete(depth)) => depth,
        _ => 0,
    }
}

/// Scan one header line starting from `depth`, or `None` when `#` ends the line.
///
/// A `:` outside brackets ends the header unless a `lambda` keyword outside
/// brackets is still waiting for its own colon. Only the keyword counts: a
/// name such as `lambda_count` or the letters inside a string literal are
/// not a lambda (#19881 review).
fn scan_compound_header_line(line: &str, mut depth: usize) -> Option<CompoundHeaderLine<'_>> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut open_lambdas = 0usize;
    for (at, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            'l' if depth == 0 && is_lambda_keyword_at(line, at) => open_lambdas += 1,
            ':' if depth == 0 && open_lambdas > 0 => open_lambdas -= 1,
            ':' if depth == 0 => {
                return Some(CompoundHeaderLine::Suite(&line[at + 1..]));
            }
            '#' => return None,
            _ => {}
        }
    }
    Some(CompoundHeaderLine::Incomplete(depth))
}

/// Whether the whole word `lambda` starts at byte `at` of `line`.
fn is_lambda_keyword_at(line: &str, at: usize) -> bool {
    let Some(rest) = line[at..].strip_prefix("lambda") else {
        return false;
    };
    !line[..at]
        .chars()
        .next_back()
        .is_some_and(is_python_identifier_char)
        && !rest.chars().next().is_some_and(is_python_identifier_char)
}

/// Selectors one line writes whose stored value names `name`, including
/// continuation lines of a wrapped right-hand side (#19558). The flag says
/// the value was wrapped over later lines.
///
/// A wrapped value is read to its own end and no further (#19881 review):
/// the bracket that closes it, the `,` that ends a display entry, or the
/// end of its statement. A later entry of the same display is another
/// selector's value. Its text is the string-masked copy, and the name must
/// be a load of the local: a string literal that spells it, an attribute
/// (`self.mode`) and a keyword of a call (`dict(mode=1)`) read nothing.
fn selectors_whose_value_reads_name_from_writes(
    writes: &[(String, String)],
    following: &[(&str, Nesting)],
    name: &str,
) -> Vec<(String, bool)> {
    let mut found: Vec<(String, bool)> = Vec::new();
    for (selector, value) in writes {
        let open = open_bracket_depth(value);
        let (reads, wrapped) = if open == 0 {
            (
                super::module_constants::mentions_identifier(value, name),
                false,
            )
        } else {
            (
                loads_name(&wrapped_value_text(value, open, following), name),
                true,
            )
        };
        if reads && !found.iter().any(|(known, _)| known == selector) {
            found.push((selector.clone(), wrapped));
        }
    }
    found
}

/// The string-masked text of a value that leaves `depth` brackets open on
/// its first line, read through the continuation lines up to its own end.
fn wrapped_value_text(first: &str, mut depth: usize, following: &[(&str, Nesting)]) -> String {
    let mut text = load_text(first, &blank_quoted_strings(first));
    for (next, next_at) in following {
        let (code, blank) = code_and_blank(next);
        let masked = load_text(code, &blank);
        let mut stop = None;
        for (index, byte) in blank.bytes().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' | b',' if depth == 0 => {
                    stop = Some(index);
                    break;
                }
                b')' | b']' | b'}' => depth -= 1,
                _ => {}
            }
        }
        text.push(' ');
        text.push_str(
            masked
                .get(..stop.unwrap_or(masked.len()))
                .unwrap_or_default(),
        );
        // With every bracket of the value closed, the value ends where its
        // statement does.
        if stop.is_some() || (depth == 0 && scan_line(next, next_at).1.is_empty()) {
            break;
        }
    }
    text
}

/// Whether `line` mentions `word`, counting identifiers inside f-string
/// interpolations on that line (#20142-class / #18735 review).
fn mentions_identifier_in_line(line: &str, word: &str) -> bool {
    let (code, blank) = code_and_blank(line);
    let loaded = load_text(code, &blank);
    super::module_constants::mentions_identifier(&loaded, word)
}

/// `blank` with the text of each f-string that interpolates restored from
/// `code`: an interpolation (`f"{mode}"`) reads names inside quotes, any
/// other string literal reads nothing. Byte offsets agree with both inputs.
fn load_text(code: &str, blank: &str) -> String {
    let mut out = blank.to_string();
    let mut search = 0usize;
    while let Some(open) = blank[search..].find(['"', '\'']).map(|at| at + search) {
        let quote = blank.as_bytes()[open];
        let Some(close) = blank[open + 1..]
            .bytes()
            .position(|byte| byte == quote)
            .map(|at| at + open + 1)
        else {
            break;
        };
        let prefix = &code[string_prefix_start(code, open)..open];
        if prefix.contains(['f', 'F'])
            && let Some(literal) = code.get(open..=close)
            && literal.contains('{')
        {
            out.replace_range(open..=close, literal);
        }
        search = close + 1;
    }
    out
}

/// Whether string-masked `text` loads the local `name`: a whole-word use
/// that is neither an attribute (`self.name`) nor a keyword (`name=1`).
fn loads_name(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let before = &text[..at];
        let after = &text[at + name.len()..];
        if before
            .chars()
            .next_back()
            .is_some_and(is_python_identifier_char)
            || after.chars().next().is_some_and(is_python_identifier_char)
        {
            return false;
        }
        let after = after.trim_start();
        !before.trim_end().ends_with('.') && (!after.starts_with('=') || after.starts_with("=="))
    })
}

/// How many brackets a stored value's text leaves open on its line.
fn open_bracket_depth(value: &str) -> usize {
    let mut depth = 0usize;
    for byte in blank_quoted_strings(value).bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// The single name a plain `name = value` line binds.
fn assigned_name(line: &str) -> Option<&str> {
    let (target, value) = line.trim().split_once('=')?;
    let target = target.trim();
    (!value.starts_with('=')
        && !target.is_empty()
        && target.chars().all(is_python_identifier_char)
        && !target.starts_with(|ch: char| ch.is_ascii_digit()))
    .then_some(target)
}

/// An `if`, `elif` or `while` header.
pub(super) fn is_condition_line(line: &str) -> bool {
    let code = line.trim_start();
    ["if", "elif", "while"].iter().any(|keyword| {
        code.strip_prefix(keyword)
            .is_some_and(|rest| rest.starts_with([' ', '(']))
    })
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The selectors one line writes with the value text each one stores. A
/// store's value text starts at its `=`; an augmented store's value is not
/// the stored value, so it lists no member below the selector.
fn stored_values(line: &str, open: &[Opener]) -> Vec<(String, String)> {
    scan_line(line, open)
        .0
        .into_iter()
        .map(|(selector, value)| {
            let stored = match value.strip_prefix('=') {
                Some(rest) if !rest.starts_with('=') => rest.trim().to_string(),
                _ => value,
            };
            (selector, stored)
        })
        .collect()
}

fn first_value<'v>(values: &'v [(String, String)], selector: &str) -> Option<&'v str> {
    values
        .iter()
        .find(|(name, _)| name == selector)
        .map(|(_, value)| value.as_str())
}

fn push_unique(selectors: &mut Vec<String>, more: Vec<String>) {
    for selector in more {
        if !selectors.contains(&selector) {
            selectors.push(selector);
        }
    }
}

/// One owner-body line after the changed line, with selector writes and the
/// nesting where it starts (#18735 selector scan cost).
struct ScannedLaterLine<'a> {
    text: &'a str,
    at_start: Nesting,
    writes: Vec<(String, String)>,
}

/// Whether any line of the owner body may write dict/list/attribute selectors.
fn owner_writes_selectors(source: &str, owner: &PythonOwner) -> bool {
    source
        .lines()
        .enumerate()
        .skip(owner.start_line.saturating_sub(1))
        .take_while(|(index, _)| *index < owner.end_line)
        .any(|(_, line)| line_may_write_selectors(line))
}

fn line_may_write_selectors(line: &str) -> bool {
    let (_, blank) = code_and_blank(line);
    blank.contains('[')
        || blank.contains('{')
        || blank.contains("setattr(")
        || (blank.contains('=') && blank.contains('('))
        || (blank.contains('.') && blank.contains('='))
}

/// The `#<index>` selectors of a changed list literal, when the owner returns
/// that list exactly as the changed line writes it (#18735): `return [...]`, or
/// `name = [...]` followed at the same depth by a plain `return name`. Between
/// the two only straight-line statements that do not name the list may stand,
/// or a store into one literal index of it, which drops that index. A call on
/// the list, a slice, a wrapping, a rebinding, an alias or a branch can move
/// an element or return another list, so each of them answers `None`, as does
/// an edit that changes the number of elements or none of them.
fn returned_list_index_selectors(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<Vec<String>> {
    let elements = top_level_list_literal_elements(line_text)?;
    let mut changed: Vec<usize> = match old_line_text {
        Some(old_line) => {
            let old_elements = top_level_list_literal_elements(old_line)?;
            if old_elements.len() != elements.len()
                || assigned_name(old_line) != assigned_name(line_text)
            {
                return None;
            }
            (0..elements.len())
                .filter(|index| elements[*index] != old_elements[*index])
                .collect()
        }
        None => (0..elements.len()).collect(),
    };
    let depth = indentation(line_text);
    // A `finally` can return something else, and a generator returns no list
    // to its caller.
    if changed.is_empty()
        || enclosed_by_try_or_with(source, owner, line, depth)
        || spans_multiline_string(source, owner)
    {
        return None;
    }
    let body = || {
        source
            .lines()
            .enumerate()
            .map(|(index, text)| (index + 1, text))
            .skip(owner.start_line.saturating_sub(1))
            .take_while(|(number, _)| *number <= owner.end_line)
    };
    let names = |text: &str, word: &str| mentions_identifier_in_line(text, word);
    // Nor does a function nested in the owner return to that caller.
    let owner_depth = body().next().map_or(0, |(_, text)| indentation(text));
    let nested =
        |text: &str| (owner_depth + 1..depth).contains(&indentation(text)) && names(text, "def");
    if body().any(|(number, text)| names(text, "yield") || (number < line && nested(text))) {
        return None;
    }
    if let Some(name) = assigned_name(line_text) {
        // A nested function, a parameter or an earlier alias may reach the
        // list too, so the name may not appear before the changed line.
        if body().any(|(number, text)| number < line && names(text, name)) {
            return None;
        }
        let mut returned = false;
        for (_, text) in body().filter(|(number, _)| *number > line) {
            let (code, _) = code_and_blank(text);
            let code = code.trim();
            if code.is_empty() {
                continue;
            }
            if indentation(text) != depth {
                return None;
            }
            if code.strip_prefix("return ").map(str::trim) == Some(name) {
                returned = true;
                break;
            }
            if let Some(index) = literal_index_store(code, name) {
                changed.retain(|known| *known != index);
                continue;
            }
            if ["return", "raise", "break", "continue", name]
                .iter()
                .any(|word| mentions_identifier_in_line(text, word))
            {
                return None;
            }
        }
        if !returned {
            return None;
        }
    }
    Some(changed.iter().map(|index| format!("#{index}")).collect())
}

/// The index `code` stores into when it is `name[<digits>] = value` with a
/// value that does not read `name`.
fn literal_index_store(code: &str, name: &str) -> Option<usize> {
    let (index, rest) = code
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('[')?
        .split_once(']')?;
    let value = rest.trim_start().strip_prefix('=')?;
    if value.starts_with('=') || super::module_constants::mentions_identifier(value, name) {
        return None;
    }
    index.trim().parse().ok()
}

/// The top-level elements of a `return [...]` or plain `name = [...]` line.
/// Returns `None` when the line is not a list display of separate elements: a
/// comprehension, a starred unpack, a nested display as an element, or an
/// assignment expression that another element could read.
fn top_level_list_literal_elements(line: &str) -> Option<Vec<String>> {
    let (code, _) = code_and_blank(line);
    let trimmed = code.trim();
    let expr = if let Some(returned) = trimmed.strip_prefix("return ") {
        returned.trim()
    } else {
        let (target, value) = trimmed.split_once('=')?;
        if value.starts_with('=') {
            return None;
        }
        let target = target.trim();
        if !target.chars().all(is_python_identifier_char)
            || target.starts_with(|ch: char| ch.is_ascii_digit())
        {
            return None;
        }
        value.trim()
    };
    let body = whole_list_literal_body(expr)?;
    let mut segments = top_level_python_segments(body);
    while segments
        .last()
        .is_some_and(|segment| segment.trim().is_empty())
    {
        segments.pop();
    }
    if segments.is_empty() {
        return None;
    }
    let mut elements = Vec::with_capacity(segments.len());
    for segment in segments {
        let segment = segment.trim();
        if segment.starts_with('*')
            || segment.starts_with('{')
            || segment.starts_with('[')
            || segment.contains(":=")
            || has_top_level_for(segment)
        {
            return None;
        }
        elements.push(segment.to_string());
    }
    Some(elements)
}

/// Whether `element` holds a `for` outside every bracket, which makes the
/// display around it a comprehension.
fn has_top_level_for(element: &str) -> bool {
    let blank = blank_quoted_strings(element);
    let mut depth = 0usize;
    let outside: String = blank
        .chars()
        .map(|ch| {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                _ if depth == 0 => return ch,
                _ => {}
            }
            ' '
        })
        .collect();
    super::module_constants::mentions_identifier(&outside, "for")
}

/// Inner text of ``expr`` when it is exactly one list display, else ``None``.
pub(super) fn whole_list_literal_body(expr: &str) -> Option<&str> {
    let expr = expr.trim();
    let bytes = expr.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
            continue;
        }
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    if expr[index + 1..].trim().is_empty() {
                        return Some(&expr[1..index]);
                    }
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

/// Ranges of call arguments at depth 0, or a fail-closed parse error.
enum CallArgRanges {
    Ok(Vec<(usize, usize)>),
    Fail,
}

fn call_arg_ranges(blank: &str, open_paren: usize) -> CallArgRanges {
    let bytes = blank.as_bytes();
    let mut depth = 0usize;
    let mut arg_start = open_paren.saturating_add(1);
    let mut args = Vec::new();
    for (index, &byte) in bytes.iter().enumerate().skip(open_paren + 1) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                if depth == 0 {
                    if byte == b')' {
                        if arg_start < index && !blank[arg_start..index].trim().is_empty() {
                            args.push((arg_start, index));
                        }
                        return CallArgRanges::Ok(args);
                    }
                    return CallArgRanges::Fail;
                }
                depth = depth.saturating_sub(1);
            }
            b',' if depth == 0 => {
                if arg_start < index && !blank[arg_start..index].trim().is_empty() {
                    args.push((arg_start, index));
                }
                arg_start = index + 1;
            }
            _ => {}
        }
    }
    CallArgRanges::Fail
}

/// Subscript and attribute stores, `setattr` names, dict-literal keys and
/// keyword arguments one line writes.
#[cfg(test)]
fn line_selectors(line: &str) -> Vec<String> {
    line_selectors_in(line, &[])
}

/// [`line_selectors`] for a line that starts inside the brackets `open`.
fn line_selectors_in(line: &str, open: &[Opener]) -> Vec<String> {
    let mut selectors: Vec<String> = Vec::new();
    for (selector, _) in scan_line(line, open).0 {
        if !selectors.contains(&selector) {
            selectors.push(selector);
        }
    }
    selectors
}

/// The selectors of one line whose written value differs from the old line's
/// (added, removed or re-valued), so `Resp(status=200, kind="html")` after
/// `kind="plain"` selects only `kind`.
fn changed_line_selectors(line: &str, old_line: &str, open: &[Opener]) -> Vec<String> {
    let new = scan_line(line, open).0;
    let old = scan_line(old_line, open).0;
    let mut selectors: Vec<String> = Vec::new();
    for (selector, value) in new.iter().chain(&old) {
        let differs = !new.contains(&(selector.clone(), value.clone()))
            || !old.contains(&(selector.clone(), value.clone()));
        if differs && !selectors.contains(selector) {
            selectors.push(selector.clone());
        }
    }
    selectors
}

/// One bracket still open at a point of the owner body, and whether what it
/// holds is nested inside a value another selector names: a dict value, a
/// keyword argument, a store's value or an element of a nested display. A
/// key written there is not a key of the result, so `{"outer": {"stable":
/// 20}}` selects `outer` and never `stable` (#18920 review).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Opener {
    bracket: u8,
    nested: bool,
}

/// The brackets open where a line starts.
type Nesting = Vec<Opener>;

/// The brackets open where 1-based `line` starts, from the owner's lines
/// before it (`start_line` is the owner's first line).
fn nesting_before(source: &str, start_line: usize, line: usize) -> Nesting {
    let mut nesting = Nesting::new();
    for text in source
        .lines()
        .take(line.saturating_sub(1))
        .skip(start_line.saturating_sub(1))
    {
        nesting = scan_line(text, &nesting).1;
    }
    nesting
}

/// Whether the bracket opening at `index` of quote-blanked `blank` holds a
/// nested value, read from the code before it. A bracket that opens a line
/// counts as nested: the line before it is not read. `return Resp(`,
/// `return {` and `out = {` build the result itself.
fn opener_nested(blank: &str, index: usize, open: &[Opener]) -> bool {
    let mut before = blank[..index].trim_end();
    // A call's `(` takes the context before its dotted callee:
    // `meta=Inner(` is a keyword's value.
    if blank.as_bytes().get(index) == Some(&b'(') {
        before = before
            .trim_end_matches(|ch: char| is_python_identifier_char(ch) || ch == '.')
            .trim_end();
    }
    match before.chars().next_back() {
        // A dict value, or an element or argument of another display or call.
        None | Some(':' | '(' | '[' | '{' | ',') => true,
        Some('=') => {
            let target = before[..before.len() - 1].trim_end();
            // `==`, `<=`, `>=`, `!=` compare; `>>=` and `<<=` are rare enough
            // to read as nested.
            if target.ends_with(['=', '!', '<', '>']) {
                return true;
            }
            // A keyword argument, or a store into a subscript or attribute,
            // is another selector's value; a plain `name = {...}` (or an
            // augmented `name |= {...}`) builds the result itself.
            let target = target.trim_end_matches(['+', '-', '*', '/', '%', '|', '&', '^', '@']);
            !open.is_empty() || !is_plain_name(target.trim())
        }
        _ => false,
    }
}

/// A bare identifier, the whole statement before a store.
fn is_plain_name(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(is_python_identifier_char)
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
}

#[cfg(test)]
std::thread_local! {
    /// Lines `scan_line` read on this thread, so a test can bound the work.
    static LINE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The selectors one line writes (each with the value text it writes) and
/// the brackets open after it, for a line that starts inside `open`.
fn scan_line(line: &str, open: &[Opener]) -> (Vec<(String, String)>, Nesting) {
    #[cfg(test)]
    LINE_SCANS.with(|scans| scans.set(scans.get() + 1));
    let (code, blank) = code_and_blank(line);
    let bytes = blank.as_bytes();
    let mut nesting: Nesting = open.to_vec();
    let mut selectors = Vec::new();
    let mut push = |selector: String, value: &str| {
        if !selector.is_empty() {
            selectors.push((selector, value.trim().to_string()));
        }
    };
    // A dict key of the result: inside exactly one display, a `{`, with no
    // nested opener around it.
    let top_level_key = |nesting: &Nesting| {
        nesting.last().is_some_and(|last| last.bracket == b'{')
            && nesting.iter().filter(|o| o.bracket != b'(').count() == 1
            && nesting.iter().all(|o| !o.nested)
    };
    // A keyword of the call that builds the result: inside calls only, none
    // of them nested.
    let top_level_keyword = |nesting: &Nesting| {
        nesting.last().is_some_and(|last| last.bracket == b'(')
            && nesting.iter().all(|o| o.bracket == b'(' && !o.nested)
    };
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            // `X["K"] = ...` / `X[0] = ...`, on a plain name at statement level
            b'[' => {
                if nesting.is_empty()
                    && is_plain_name(blank[..index].trim())
                    && let Some(close) = closing_bracket(&blank, index)
                    && let Some(key) = literal_key(&code[index + 1..close])
                    && is_store(&blank[close + 1..])
                {
                    push(key, &code[close + 1..]);
                }
                let nested = opener_nested(&blank, index, &nesting);
                nesting.push(Opener {
                    bracket: b'[',
                    nested,
                });
            }
            b'(' | b'{' => {
                let nested = opener_nested(&blank, index, &nesting);
                nesting.push(Opener {
                    bracket: *byte,
                    nested,
                });
            }
            b']' | b')' | b'}' => {
                nesting.pop();
            }
            // `X.attr = ...`, on a plain name at statement level
            b'.' => {
                let rest = &blank[index + 1..];
                let name_len = rest
                    .chars()
                    .take_while(|ch| is_python_identifier_char(*ch))
                    .map(char::len_utf8)
                    .sum::<usize>();
                if name_len > 0
                    && nesting.is_empty()
                    && is_plain_name(blank[..index].trim())
                    && is_store(&rest[name_len..])
                {
                    push(
                        attribute_selector(&rest[..name_len]),
                        &code[index + 1 + name_len..],
                    );
                }
            }
            // `{"K": v}`
            b':' => {
                let before = code[..index].trim_end();
                if top_level_key(&nesting)
                    && let Some(quote) = before
                        .chars()
                        .next_back()
                        .filter(|ch| *ch == '"' || *ch == '\'')
                    && let Some(open) = before[..before.len() - 1].rfind(quote)
                    && let Some(key) = literal_key(&before[string_prefix_start(before, open)..])
                {
                    push(key, value_until(code, &blank, index + 1));
                } else if top_level_key(&nesting)
                    && let Some(key) = decimal_key_before(before)
                {
                    // #19558: `{16: [8, 7]}` keys the result by the integer
                    // `16`, which `response[16]` reads as `#16`.
                    push(key, value_until(code, &blank, index + 1));
                }
            }
            // `Call(kind=...)`
            b'=' => {
                let next = bytes.get(index + 1).copied();
                let prev = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
                if next == Some(b'=') || matches!(prev, Some(b'=' | b'!' | b'<' | b'>')) {
                    continue;
                }
                let before = blank[..index].trim_end();
                let name_start = before
                    .char_indices()
                    .rev()
                    .take_while(|(_, ch)| is_python_identifier_char(*ch))
                    .last()
                    .map(|(at, _)| at);
                if let Some(start) = name_start
                    && top_level_keyword(&nesting)
                    && enclosing_callee(&blank, index).is_some()
                    && before[..start].trim_end().ends_with(['(', ','])
                {
                    // A keyword builds a dict (`dict(kind=..)`) or an object
                    // (`Resp(kind=..)`), read by key or by attribute (#18742).
                    let value = value_until(code, &blank, index + 1);
                    push(before[start..].to_string(), value);
                    push(attribute_selector(&before[start..]), value);
                }
            }
            _ => {}
        }
    }
    // `setattr(obj, "attr", value)` — depth-0 comma scan (#18735 item 4).
    for (at, _) in blank.match_indices("setattr(") {
        let open_paren = at + "setattr(".len() - 1;
        if blank.as_bytes().get(open_paren) != Some(&b'(') {
            continue;
        }
        if let CallArgRanges::Ok(args) = call_arg_ranges(&blank, open_paren)
            && args.len() == 3
            && let Some((start, end)) = args.get(1)
            && let Some(name) =
                literal_key(code.get(*start..*end).map(str::trim).unwrap_or_default())
            && !name.starts_with('#')
        {
            let tail = code.get(*start..).unwrap_or_default();
            push(attribute_selector(&name), tail);
        }
    }
    (selectors, nesting)
}

/// The text from `start` to the first `,` or closing bracket outside nested
/// brackets.
fn value_until<'c>(code: &'c str, blank: &str, start: usize) -> &'c str {
    let mut depth = 0usize;
    let mut stop = blank.len();
    for (index, byte) in blank.bytes().enumerate().skip(start) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' if depth == 0 => {
                stop = index;
                break;
            }
            b']' | b')' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                stop = index;
                break;
            }
            _ => {}
        }
    }
    code.get(start..stop).unwrap_or_default()
}

/// The line without its comment, and the same text with quoted strings
/// blanked (byte offsets agree).
fn code_and_blank(line: &str) -> (&str, String) {
    let mut blank = blank_quoted_strings(line);
    let cut = blank.find('#').unwrap_or(blank.len());
    blank.truncate(cut);
    (&line[..cut], blank)
}

/// `rest` starts an assignment (`= ...`, not `==`) or augmented assignment.
fn is_store(rest: &str) -> bool {
    let rest = rest.trim_start();
    (rest.starts_with('=') && !rest.starts_with("=="))
        || AUGMENTED_OPERATORS.iter().any(|op| rest.starts_with(op))
}

/// The byte index of the `]` closing the `[` at `open`, in quote-blanked text.
fn closing_bracket(blank: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in blank.bytes().enumerate().skip(open) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b']').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// A single quoted string (`"K"`, `'K'`) without quotes, or an integer
/// literal marked `#` (`#0`), so `out[0]` and `out["0"]` stay distinct keys
/// (#18730 review).
///
/// A string prefix counts too (#18742): `r"K"` and `u"K"` spell the key
/// `"K"`, a bytes key `b"K"` is a different key (`#b:K`), and an f-string
/// or any other prefix is no literal key.
fn literal_key(text: &str) -> Option<String> {
    let text = text.trim();
    if is_integer_text(text) {
        return Some(format!("#{text}"));
    }
    let prefix_len = text
        .find(['"', '\''])
        .filter(|at| *at <= 2 && text[..*at].chars().all(|ch| ch.is_ascii_alphabetic()))?;
    let prefix = text[..prefix_len].to_ascii_lowercase();
    let bytes = match prefix.as_str() {
        "" | "r" | "u" => false,
        "b" | "rb" | "br" => true,
        _ => return None,
    };
    let text = &text[prefix_len..];
    let quote = text.chars().next().filter(|ch| *ch == '"' || *ch == '\'')?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    if inner.contains(quote) || inner.contains('\\') {
        return None;
    }
    Some(if bytes {
        format!("#b:{inner}")
    } else {
        string_selector(inner)
    })
}

/// The byte where the string literal whose quote opens at `open` starts,
/// prefix letters included (`b"k"`, `rb'k'`).
fn string_prefix_start(text: &str, open: usize) -> usize {
    let letters = text[..open]
        .bytes()
        .rev()
        .take_while(u8::is_ascii_alphabetic)
        .count();
    open - letters
}

/// The selector for the attribute `name` (`out.name = ..`, `setattr(out,
/// "name", ..)`, `r.name`). It starts with `.`, which a string key never
/// does after [`string_selector`], so `out.code` and `out["code"]` stay
/// distinct (#18742).
fn attribute_selector(name: &str) -> String {
    format!(".{name}")
}

/// The integer key a display spells right before a `:` (`{16: ..`,
/// `, -1: ..`): a decimal literal that is the whole key, opened by the
/// display's `{` or a `,`. A hex, underscored, computed or other key reads as
/// none.
fn decimal_key_before(before: &str) -> Option<String> {
    let digits = before.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let mut start = before.len() - digits;
    if before[..start].ends_with('-') {
        start -= 1;
    }
    let opener = before[..start].trim_end();
    (opener.ends_with('{') || opener.ends_with(','))
        .then(|| literal_key(&before[start..]))
        .flatten()
}

/// Whether `text` is an integer literal (optional `-`, then digits), with
/// no width limit: `9223372036854775808` is an integer too (#18730 review).
fn is_integer_text(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
}

/// The selector for a string key. Integer keys are `#<int>`, so a string key
/// that starts with `#` gains one more `#`: `"#0"` is `##0` and never meets
/// the integer key `0` (#18730 review). Attribute selectors start with `.`,
/// so a string key that starts with `.` gains a `#` too (#18742).
fn string_selector(key: &str) -> String {
    if key.starts_with(['#', '.']) {
        format!("#{key}")
    } else {
        key.to_string()
    }
}

/// Whether the assertion text reads the result local whole (an operand of
/// the comparison or of an `assert*` call) or through a key, index or
/// attribute among `selectors` (`local["K"]`, `local[0]`, `local.get("K")`,
/// `local.attr`). Any other use (`len(local)`, `local.items()`, a variable
/// subscript, another key) does not observe the change.
pub(super) fn oracle_reads_result_local(
    text: &str,
    local: &str,
    selectors: Option<&[String]>,
) -> bool {
    if local.is_empty() {
        return false;
    }
    // #19801: every key the changed line writes is replaced before the
    // owner returns, so no read of the result observes the change.
    if selectors.is_some_and(<[String]>::is_empty) {
        return false;
    }
    let blank = blank_quoted_strings(text);
    let selected = |key: &str| selectors.is_some_and(|keys| keys.iter().any(|k| k == key));
    blank.match_indices(local).any(|(idx, _)| {
        let end = idx + local.len();
        if blank[..idx]
            .chars()
            .next_back()
            .is_some_and(|prev| prev == '.' || is_python_identifier_char(prev))
            || blank[end..]
                .chars()
                .next()
                .is_some_and(is_python_identifier_char)
            || python_text_hides_code(text, idx)
        {
            return false;
        }
        let (first, mut at) = member_step(text, &blank, end);
        let mut path = match first {
            MemberStep::Member(key) if selected(&key) => key,
            MemberStep::Member(_) | MemberStep::Opaque | MemberStep::Call => return false,
            MemberStep::End => return whole_operand(&blank, idx, end),
        };
        // A read that goes on below the selected member observes the change
        // only through a member the changed line re-values (#19685).
        loop {
            let (step, next) = member_step(text, &blank, at);
            match step {
                // A method called on the member reads all of it.
                MemberStep::End | MemberStep::Call => return true,
                MemberStep::Opaque => return false,
                MemberStep::Member(key) => {
                    path = nested::member_path(&path, &key);
                    if !selected(&path) {
                        return false;
                    }
                    at = next;
                }
            }
        }
    })
}

/// The selector of the member access `text` spells (`["K"]`, `[0]`, `.attr`).
pub(super) fn member_selector(text: &str) -> Option<String> {
    match member_step(text, &blank_quoted_strings(text), 0).0 {
        MemberStep::Member(key) => Some(key),
        MemberStep::Opaque | MemberStep::Call | MemberStep::End => None,
    }
}

/// The literal member an assertion reads first of the value that ends at byte
/// `at`: a local's name, or with `called` a callee whose argument list opens
/// there. `None` when it reads the value whole or in a way this module cannot
/// name.
pub(super) fn first_member_read(
    text: &str,
    blank: &str,
    at: usize,
    called: bool,
) -> Option<String> {
    let at = if called {
        if !blank[at..].starts_with('(') {
            return None;
        }
        closing_paren(blank, at)? + 1
    } else {
        at
    };
    match member_step(text, blank, at).0 {
        MemberStep::Member(key) => Some(key),
        MemberStep::Opaque | MemberStep::Call | MemberStep::End => None,
    }
}

/// One member access after a value in an assertion.
enum MemberStep {
    /// `["K"]`, `[0]`, `.get("K")` or `.attr` (not called).
    Member(String),
    /// A subscript or `.get` whose key is not a literal, or one the reader
    /// cannot close.
    Opaque,
    /// A method call (`.lower()`, `.items()`) on the value.
    Call,
    /// Anything else: the value is read as it is.
    End,
}

/// The member access starting at byte `at` of the assertion, and the byte
/// after it.
fn member_step(text: &str, blank: &str, at: usize) -> (MemberStep, usize) {
    let rest = &blank[at..];
    if rest.starts_with('[') {
        return match closing_bracket(blank, at) {
            Some(close) => match literal_key(&text[at + 1..close]) {
                Some(key) => (MemberStep::Member(key), close + 1),
                None => (MemberStep::Opaque, close + 1),
            },
            None => (MemberStep::Opaque, blank.len()),
        };
    }
    if let Some(args) = rest.strip_prefix(".get(") {
        let start = at + ".get(".len();
        let arg_end = args
            .find([',', ')'])
            .map_or(text.len(), |offset| start + offset);
        let Some(close) = closing_paren(blank, start - 1) else {
            return (MemberStep::Opaque, blank.len());
        };
        return match literal_key(&text[start..arg_end]) {
            Some(key) => (MemberStep::Member(key), close + 1),
            None => (MemberStep::Opaque, close + 1),
        };
    }
    if let Some(after_dot) = rest.strip_prefix('.') {
        let name_len = after_dot
            .chars()
            .take_while(|ch| is_python_identifier_char(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        let called = after_dot[name_len..].trim_start().starts_with('(');
        if name_len > 0 && !called {
            return (
                MemberStep::Member(attribute_selector(&after_dot[..name_len])),
                at + 1 + name_len,
            );
        }
        if name_len > 0 {
            return (MemberStep::Call, at);
        }
        return (MemberStep::Opaque, blank.len());
    }
    (MemberStep::End, at)
}

/// The byte index of the `)` closing the `(` at `open`, in quote-blanked text.
fn closing_paren(blank: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in blank.bytes().enumerate().skip(open) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b')').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The local at `idx..end` is a whole comparison operand or a whole argument
/// of an `assert*` call.
fn whole_operand(blank: &str, idx: usize, end: usize) -> bool {
    let after = blank[end..].trim_start();
    let ends_operand = after.is_empty()
        || after.starts_with("==")
        || after.starts_with("!=")
        || after.starts_with(')')
        || after.starts_with(',')
        || after.starts_with('#');
    let before = blank[..idx].trim_end();
    let starts_operand = before.is_empty()
        || before == "assert"
        || before.ends_with(" assert")
        || before.ends_with("==")
        || before.ends_with("!=");
    if ends_operand && starts_operand {
        return true;
    }
    // `self.assertEqual(local, expected)` / `assertDictEqual(expected, local)`
    if ends_operand && (before.ends_with('(') || before.ends_with(',')) {
        return enclosing_callee(blank, idx).is_some_and(|callee| {
            callee
                .rsplit('.')
                .next()
                .is_some_and(|name| name.starts_with("assert"))
        });
    }
    false
}

/// The dotted callee before the innermost unclosed `(` before `idx`.
fn enclosing_callee(blank: &str, idx: usize) -> Option<&str> {
    let mut depth = 0usize;
    let open = blank[..idx].char_indices().rev().find_map(|(at, ch)| {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' if depth == 0 => return Some(at),
            '(' | '[' | '{' => depth = depth.saturating_sub(1),
            _ => {}
        }
        None
    })?;
    let before = &blank[..open];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_python_identifier_char(*ch) || *ch == '.')
        .last()
        .map(|(at, _)| at)?;
    Some(&before[start..])
}

/// Whether the test body can change `local` in place: a mutating method call,
/// a subscript or attribute store, `del local[...]`, passing it to a call that
/// may change it, or binding it to another name. A body that does not parse
/// counts as a change.
pub(super) fn result_local_mutated(
    body: &str,
    local: &str,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> bool {
    // Call arguments are read from the parsed body, so extra parentheses,
    // keywords and multi-line calls cannot hide a helper (#17695 review).
    // A body that does not parse cannot rule out a call or an alias, so the
    // local counts as changed (#18730 review).
    if call_argument_may_change(body, local, builtin_shadowed).unwrap_or(true) {
        return true;
    }
    body.lines().any(|line| {
        let (_, blank) = code_and_blank(line);
        blank.match_indices(local).any(|(idx, _)| {
            let end = idx + local.len();
            if blank[..idx]
                .chars()
                .next_back()
                .is_some_and(|prev| prev == '.' || is_python_identifier_char(prev))
                || blank[end..]
                    .chars()
                    .next()
                    .is_some_and(is_python_identifier_char)
            {
                return false;
            }
            let before = blank[..idx].trim_end();
            if before == "del" || before.ends_with(" del") {
                return true;
            }
            // Walk `.name` and `[...]` accessors: a store at the end of the
            // chain, or a mutating call anywhere in it, changes the local.
            let mut at = end;
            loop {
                let rest = &blank[at..];
                if rest.starts_with('[') {
                    let Some(close) = closing_bracket(&blank, at) else {
                        return false;
                    };
                    at = close + 1;
                } else if let Some(after_dot) = rest.strip_prefix('.') {
                    let name_len = after_dot
                        .chars()
                        .take_while(|ch| is_python_identifier_char(*ch))
                        .map(char::len_utf8)
                        .sum::<usize>();
                    if name_len == 0 {
                        return false;
                    }
                    let name = &after_dot[..name_len];
                    if after_dot[name_len..].trim_start().starts_with('(') {
                        return MUTATING_METHODS.contains(&name);
                    }
                    at += 1 + name_len;
                } else {
                    break;
                }
            }
            if at > end {
                return is_store(&blank[at..]);
            }
            false
        })
    })
}

/// Builtins that read an argument without changing it.
const READ_ONLY_BUILTINS: &[&str] = &[
    "all",
    "any",
    "bool",
    "dict",
    "float",
    "frozenset",
    "hasattr",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "repr",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
];

/// Whether the parsed `body` may change or alias `local` (#18706, #18730
/// review). Every use of the local must be one of these reads:
///
/// - an operand of a comparison, or a truth test of `assert`, `if`, `while`
///   or a conditional expression (through `and`, `or` and `not`);
/// - the receiver of a subscript or attribute read, or of a method call
///   other than a known mutating method;
/// - a positional, starred or keyword argument of a bare read-only builtin
///   the test and its module do not rebind, or of a `self.assertX` method;
/// - the iterable of a `for` loop, a formatted value, or a bare expression
///   statement.
///
/// Any other use (an assignment value, a container element, a `with` item, a
/// return, any other call argument) may alias or change it, as do a second
/// binding of the name, a subscript or attribute store or delete through
/// it, and any use inside a lambda, comprehension or nested definition,
/// whose own names this reader does not resolve. `None` when the body does
/// not parse.
fn call_argument_may_change(
    body: &str,
    local: &str,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> Option<bool> {
    local_may_change(body, local, builtin_shadowed, 0)
}

/// How many names bound from a read of the local ([`call_argument_may_change`])
/// are followed before the reader gives up and counts the local as changed.
const READ_ALIAS_DEPTH: usize = 3;

fn local_may_change(
    body: &str,
    local: &str,
    builtin_shadowed: &dyn Fn(&str) -> bool,
    depth: usize,
) -> Option<bool> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
    use rustpython_parser::ast::{Expr, ExprContext, Mod, Ranged, Stmt, UnaryOp};
    use rustpython_parser::text_size::TextRange;
    let wrapped = format!("if True:\n{body}");
    let (module, parsed_text) = match parse(body, Mode::Module, "<python-test-body>") {
        Ok(module) => (module, body),
        Err(_) => (
            parse(&wrapped, Mode::Module, "<python-test-body>").ok()?,
            wrapped.as_str(),
        ),
    };
    let Mod::Module(module) = module else {
        return None;
    };
    let statements = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        other => other,
    };
    let is_local = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == local);
    let mut safe: Vec<TextRange> = Vec::new();
    let mut scopes: Vec<TextRange> = Vec::new();
    let mut uses: Vec<TextRange> = Vec::new();
    let mut bindings = 0usize;
    let mut changes = false;
    // Names bound to a value read out of the local (`inner = r["a"]`); each
    // must itself be only read, or the nested value may change (#18742).
    let mut read_aliases: Vec<String> = Vec::new();

    fn truth_test(expr: &Expr, is_local: &dyn Fn(&Expr) -> bool, safe: &mut Vec<TextRange>) {
        match expr {
            Expr::BoolOp(bool_op) => {
                for value in &bool_op.values {
                    truth_test(value, is_local, safe);
                }
            }
            Expr::UnaryOp(unary) if unary.op == UnaryOp::Not => {
                truth_test(&unary.operand, is_local, safe);
            }
            other if is_local(other) => safe.push(other.range()),
            _ => {}
        }
    }
    // A subscript, attribute or call chain that starts at the local:
    // `r["a"]`, `r.items`, and `r.get("a")` (through the called method, so
    // `r.get("a").clear()` changes `r`, #18742).
    fn roots_at_local(expr: &Expr, is_local: &dyn Fn(&Expr) -> bool) -> bool {
        match expr {
            Expr::Subscript(subscript) => roots_at_local(&subscript.value, is_local),
            Expr::Attribute(attribute) => roots_at_local(&attribute.value, is_local),
            Expr::Call(call) => roots_at_local(&call.func, is_local),
            Expr::NamedExpr(named) => roots_at_local(&named.value, is_local),
            other => is_local(other),
        }
    }
    // A value read out of the local, not the local itself.
    fn read_of_local(expr: &Expr, is_local: &dyn Fn(&Expr) -> bool) -> bool {
        !is_local(expr) && roots_at_local(expr, is_local)
    }
    // Record `name = <read of local>`; any other target shape counts as a
    // change, since this reader does not follow it.
    fn bind_read(
        target: &Expr,
        value: &Expr,
        is_local: &dyn Fn(&Expr) -> bool,
        aliases: &mut Vec<String>,
        changes: &mut bool,
    ) {
        if !read_of_local(value, is_local) {
            return;
        }
        match target {
            Expr::Name(name) => aliases.push(name.id.to_string()),
            _ => *changes = true,
        }
    }

    super::module_constants::visit_statements(statements, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => scopes.push(function.range),
        Stmt::AsyncFunctionDef(function) => scopes.push(function.range),
        Stmt::ClassDef(class) => scopes.push(class.range),
        Stmt::Assert(assert) => truth_test(&assert.test, &is_local, &mut safe),
        Stmt::If(stmt) => truth_test(&stmt.test, &is_local, &mut safe),
        Stmt::While(stmt) => truth_test(&stmt.test, &is_local, &mut safe),
        Stmt::AugAssign(assign) if is_local(&assign.target) => changes = true,
        Stmt::Assign(assign) => {
            if let [target] = assign.targets.as_slice() {
                bind_read(
                    target,
                    &assign.value,
                    &is_local,
                    &mut read_aliases,
                    &mut changes,
                );
            } else if read_of_local(&assign.value, &is_local) {
                changes = true;
            }
        }
        Stmt::AnnAssign(assign) => {
            if let Some(value) = &assign.value {
                bind_read(
                    &assign.target,
                    value,
                    &is_local,
                    &mut read_aliases,
                    &mut changes,
                );
            }
        }
        Stmt::For(stmt) if is_local(&stmt.iter) => safe.push(stmt.iter.range()),
        Stmt::Expr(stmt) if is_local(&stmt.value) => safe.push(stmt.value.range()),
        // #18742: the expression visitor does not walk `case ... if guard`,
        // so a guard could pass the local anywhere unseen.
        Stmt::Match(stmt) if stmt.cases.iter().any(|case| case.guard.is_some()) => {
            changes = true;
        }
        _ => {}
    });
    super::module_constants::visit_exprs_in_statements(statements, &mut |expr| match expr {
        Expr::Name(name) if name.id.as_str() == local => match name.ctx {
            ExprContext::Load => uses.push(name.range),
            ExprContext::Store => bindings += 1,
            ExprContext::Del => changes = true,
        },
        Expr::Lambda(_)
        | Expr::ListComp(_)
        | Expr::SetComp(_)
        | Expr::DictComp(_)
        | Expr::GeneratorExp(_) => scopes.push(expr.range()),
        Expr::IfExp(if_exp) => truth_test(&if_exp.test, &is_local, &mut safe),
        Expr::NamedExpr(named) => {
            bind_read(
                &named.target,
                &named.value,
                &is_local,
                &mut read_aliases,
                &mut changes,
            );
        }
        Expr::Compare(compare) => {
            for operand in std::iter::once(compare.left.as_ref()).chain(&compare.comparators) {
                if is_local(operand) {
                    safe.push(operand.range());
                }
            }
        }
        Expr::Subscript(subscript) => {
            if subscript.ctx != ExprContext::Load && roots_at_local(&subscript.value, &is_local) {
                changes = true;
            } else if is_local(&subscript.value) {
                safe.push(subscript.value.range());
            }
        }
        Expr::Attribute(attribute) => {
            if attribute.ctx != ExprContext::Load && roots_at_local(&attribute.value, &is_local) {
                changes = true;
            } else if is_local(&attribute.value) {
                safe.push(attribute.value.range());
            }
        }
        Expr::FormattedValue(formatted) if is_local(&formatted.value) => {
            safe.push(formatted.value.range());
        }
        Expr::Call(call) => {
            if let Expr::Attribute(attribute) = call.func.as_ref()
                && roots_at_local(&attribute.value, &is_local)
                && MUTATING_METHODS.contains(&attribute.attr.as_str())
            {
                changes = true;
            }
            if callee_reads_only(&call.func, builtin_shadowed) {
                let arguments = call
                    .args
                    .iter()
                    .chain(call.keywords.iter().map(|keyword| &keyword.value));
                for argument in arguments {
                    let argument = match argument {
                        Expr::Starred(starred) => starred.value.as_ref(),
                        other => other,
                    };
                    if is_local(argument) {
                        safe.push(argument.range());
                    }
                }
            }
        }
        _ => {}
    });
    let inside = |ranges: &[TextRange], range: TextRange| {
        ranges.iter().any(|outer| outer.contains_range(range))
    };
    // A load the AST walk never reached (a lambda default, an `except` type
    // or a `match` pattern) could hide any use, so every identifier token of
    // the local in the body text must be a visited name (#18730 review).
    let token_count = local_name_tokens(parsed_text, local)?;
    if changes
        || bindings > 1
        || token_count > uses.len() + bindings
        || uses
            .iter()
            .any(|&range| inside(&scopes, range) || !safe.contains(&range))
    {
        return Some(true);
    }
    for alias in read_aliases {
        if alias == local
            || depth >= READ_ALIAS_DEPTH
            || local_may_change(body, &alias, builtin_shadowed, depth + 1) != Some(false)
        {
            return Some(true);
        }
    }
    Some(false)
}

/// How many name tokens of `body` spell `local`, not counting attribute
/// names after a `.`. Strings and comments are separate tokens, so text in
/// them does not count. `None` when the body does not lex.
fn local_name_tokens(body: &str, local: &str) -> Option<usize> {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let mut count = 0usize;
    let mut after_dot = false;
    for token in lex(body, Mode::Module) {
        let (tok, _) = token.ok()?;
        if let Tok::Name { name } = &tok
            && name.as_str() == local
            && !after_dot
        {
            count += 1;
        }
        after_dot = matches!(tok, Tok::Dot);
    }
    Some(count)
}

/// A bare read-only builtin or a unittest `self.assertX` method.
fn callee_reads_only(
    func: &rustpython_parser::ast::Expr,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> bool {
    use rustpython_parser::ast::Expr;
    match func {
        Expr::Name(name) => {
            READ_ONLY_BUILTINS.contains(&name.id.as_str()) && !builtin_shadowed(name.id.as_str())
        }
        Expr::Attribute(attribute) => {
            matches!(attribute.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
                && attribute
                    .attr
                    .as_str()
                    .strip_prefix("assert")
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|first| first.is_ascii_uppercase())
        }
        _ => false,
    }
}

/// Whether the assertion starting on file line `assertion_line` runs every
/// time the bind of `local` runs: it follows the bind at the same indentation
/// with no dedent between, and every block enclosing the bind is a `with`
/// that cannot skip its body (not `pytest.raises`, `assertRaises` or
/// `suppress`). An `if`, loop, `try` or `match` around them refuses.
pub(super) fn assertion_runs_after_bind(
    test: &PythonTest,
    local: &str,
    assertion_line: Option<usize>,
) -> bool {
    let Some(assert_index) = assertion_line.and_then(|line| line.checked_sub(test.line)) else {
        return false;
    };
    let lines: Vec<&str> = test.body_text.lines().collect();
    let code = |line: &str| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    };
    let binds = |line: &str| {
        line.trim_start().strip_prefix(local).is_some_and(|rest| {
            let rest_trimmed = rest.trim_start();
            !rest.starts_with(is_python_identifier_char)
                && rest_trimmed.starts_with('=')
                && !rest_trimmed.starts_with("==")
        })
    };
    let Some(bind_index) = lines.iter().take(assert_index).position(|line| binds(line)) else {
        return false;
    };
    let Some(assert_text) = lines.get(assert_index) else {
        return false;
    };
    let indent = leading_whitespace(lines[bind_index]);
    if leading_whitespace(assert_text) != indent {
        return false;
    }
    if lines[bind_index + 1..assert_index]
        .iter()
        .any(|line| code(line) && leading_whitespace(line) < indent)
    {
        return false;
    }
    let mut level = indent;
    for line in lines[..bind_index].iter().rev().filter(|line| code(line)) {
        let line_indent = leading_whitespace(line);
        if line_indent >= level {
            continue;
        }
        level = line_indent;
        let header = line.trim_start();
        if header.starts_with("def ") || header.starts_with("async def ") {
            return true;
        }
        let with_header = header.starts_with("with ") || header.starts_with("async with ");
        let lower = header.to_ascii_lowercase();
        if !with_header || lower.contains("raises") || lower.contains("suppress") {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests;
