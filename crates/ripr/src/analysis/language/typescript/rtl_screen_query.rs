//! Testing Library screen queries on a rendered component (#17571).
//!
//! `render(<Badge n={10} />)` followed by
//! `expect(screen.getByText("9+")).toBeInTheDocument()` or
//! `expect(screen.getByText("9+").textContent).toBe("9+")` names neither the
//! owner nor its return value, yet `getByText` with a string literal throws
//! unless exactly one element's whole (trimmed, whitespace-collapsed) text is
//! that literal. When the edit adds or removes that literal from the rendered
//! JSX, the query fails on one side of the diff, so the assertion pins the
//! changed text exactly.
//!
//! The credit is deliberately narrow and fail-closed:
//!
//! - the change is a returned value of a component owner (`OwnerKind::Component`), and the test
//!   renders the owner as a JSX element (`<Owner .../>`, no alias), and every `render(...)`
//!   call holds that element alone (optionally inside attribute-less DOM wrappers), so no
//!   other component or text in the tree can render the literal;
//! - the query is a single-element throwing query (`getBy*`, or an awaited `findBy*`) on
//!   Testing Library's `screen`, or one destructured from `render(...)`;
//!   `queryBy*` returns `null` and its meaning depends on a negation the
//!   assertion record does not carry, and `getAllBy*` counts, so neither is
//!   credited;
//! - the query text is a plain string literal: `ByText` with no options, or
//!   `ByRole` with exactly `{ name: <literal> }`. A regex, a function
//!   matcher or `{ exact: false }` matches more than one text;
//! - the literal is rendered text of the changed line (a quoted literal that
//!   is not an attribute value, or a JSX text child) whose count differs
//!   between the old and the new line (absent on one side), and it appears nowhere else in the
//!   owner source, nor as an attribute value (`aria-label="Save"`) on either line or in the
//!   owner; neither line holds an unreadable literal; the test body names it on no JSX line
//!   and quotes it exactly only inside
//!   `expect(` lines. A literal for
//!   another arm (`"3"` while the edit moves the
//!   `"9+"` arm) is not credited.
//!
//! `toHaveTextContent` alone, a regex query and every other shape keep their
//! existing reading.

use super::*;

/// Single-element queries that throw (`getBy*`) or reject (`findBy*`) when no
/// element, or more than one, matches.
const THROWING_TEXT_QUERIES: [&str; 2] = ["getByText", "findByText"];
const THROWING_ROLE_QUERIES: [&str; 2] = ["getByRole", "findByRole"];

/// The credited screen-query pins for one change.
pub(crate) fn ts_rtl_screen_query_facts(
    probe_family: &ProbeFamily,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> PinFacts {
    let mut facts = PinFacts::default();
    let Some(old_line_text) = old_line_text else {
        return facts;
    };
    if *probe_family != ProbeFamily::ReturnValue || owner.owner_kind != OwnerKind::Component {
        return facts;
    }
    let Some(owner_source) = owner.source_text.as_deref() else {
        return facts;
    };
    // An unreadable line (escape, template substitution, apostrophe in JSX
    // text) has unknown rendered texts, not none: nothing is credited.
    let (Some(old_texts), Some(new_texts)) =
        (rendered_texts(old_line_text), rendered_texts(line_text))
    else {
        return facts;
    };
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if !super::jsx_render::contains_jsx_element_name(&test.file, &test.body_text, &owner.name)
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || !renders_owner_alone(&test.body_text, &owner.name)
        {
            continue;
        }
        let screen_imported = test.imports_in_file.iter().any(|import| {
            is_testing_library_source(&import.source)
                && !import.namespace
                && import.local == "screen"
                && import.imported.as_deref() == Some("screen")
        });
        let render_imported = test.imports_in_file.iter().any(|import| {
            is_testing_library_source(&import.source)
                && !import.namespace
                && import.imported.as_deref() == Some("render")
        });
        for assertion in &test.assertions {
            let Some(observed) = assertion.observed_expression.as_deref() else {
                continue;
            };
            let Some(query) = parse_screen_query(observed) else {
                continue;
            };
            let receiver_ok = match query.receiver {
                QueryReceiver::Screen => screen_imported,
                QueryReceiver::Bare => {
                    render_imported && destructured_from_render(&test.body_text, query.name)
                }
            };
            if !receiver_ok {
                continue;
            }
            let old_count = count_of(&old_texts, &query.text);
            let new_count = count_of(&new_texts, &query.text);
            // The literal must be wholly added or wholly removed: a line that
            // still renders it after the edit (two arms losing one copy) can
            // render it on both sides for the props the test passes.
            if old_count == new_count || old_count.min(new_count) != 0 {
                continue;
            }
            // The literal must be rendered only by the changed line: any other
            // occurrence in the owner could still render it after the edit.
            if owner_source.matches(query.text.as_str()).count()
                != line_text.matches(query.text.as_str()).count()
            {
                continue;
            }
            // An attribute value (`aria-label="Save"`, `title={'Save'}`) can
            // supply an accessible name, or other matched text, on both sides
            // of the edit while the rendered-text count moves.
            if [old_line_text, line_text, owner_source]
                .iter()
                .any(|source| attribute_value_names(source, &query.text))
            {
                continue;
            }
            // A literal the test itself supplies (a sibling element in the
            // rendered JSX, or a prop value built before `render`) may be on
            // screen on both sides of the edit.
            if test_supplies_text(&test.body_text, &query.text) {
                continue;
            }
            facts.credit(&test.file, assertion);
        }
    }
    facts
}

/// The next step for a weak finding on a component's returned JSX (#17571):
/// name the rendered text to query instead of an equality on the returned
/// element, which no test can write. `None` for any other change.
pub(crate) fn ts_component_text_recommendation(
    owner: &TypeScriptOwner,
    probe_family: &ProbeFamily,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<String> {
    if *probe_family != ProbeFamily::ReturnValue || owner.owner_kind != OwnerKind::Component {
        return None;
    }
    let returned = line_text.trim().strip_prefix("return")?.trim_start();
    if !returned.starts_with('<') {
        return None;
    }
    // An unreadable side leaves the changed text unknown: name no literal.
    let new_texts = rendered_texts(line_text);
    let old_texts = match old_line_text {
        Some(old) => rendered_texts(old),
        None => Some(Vec::new()),
    };
    let changed = match (&new_texts, &old_texts) {
        (Some(new_texts), Some(old_texts)) => new_texts
            .iter()
            .find(|text| count_of(new_texts, text) != count_of(old_texts, text))
            .or_else(|| {
                old_texts
                    .iter()
                    .find(|text| count_of(new_texts, text) != count_of(old_texts, text))
            }),
        _ => None,
    };
    let name = &owner.name;
    Some(match changed {
        Some(text) => format!(
            "TypeScript preview advisory: render `<{name} />` with props that produce the changed output and assert its text with an exact string query, such as `expect(screen.getByText({text:?})).toBeInTheDocument()` (a regex or `toHaveTextContent` also matches other text); no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
        None => format!(
            "TypeScript preview advisory: render `<{name} />` with props that reach the changed output and assert the text it renders with an exact string query (`screen.getByText(\"...\")`), not an equality on the returned element; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
    })
}

/// Whether every `render(` call in the test body (at least one) renders the
/// owner element alone: `<Owner .../>`, self-closing, with no JSX in its
/// props, optionally wrapped in fragments or attribute-less lowercase DOM tags
/// that hold nothing else. Any other component, text or option (`wrapper`) in
/// the call could render the queried literal on both sides of the edit.
fn renders_owner_alone(body: &str, owner: &str) -> bool {
    let mut calls = 0;
    for (idx, _) in body.match_indices("render(") {
        let Some(argument) = call_argument(&body[idx + "render(".len()..]) else {
            return false;
        };
        if !owner_element_alone(argument, owner) {
            return false;
        }
        calls += 1;
    }
    calls > 0
}

/// The text up to the parenthesis closing an already opened call, skipping
/// nested parentheses and quoted literals. `None` when it never closes.
fn call_argument(after_open: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (idx, ch) in after_open.char_indices() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' if depth == 0 => return Some(&after_open[..idx]),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn owner_element_alone(argument: &str, owner: &str) -> bool {
    let mut tree = argument.trim();
    loop {
        if let Some(inner) = tree
            .strip_prefix("<>")
            .and_then(|rest| rest.strip_suffix("</>"))
        {
            tree = inner.trim();
            continue;
        }
        let Some(rest) = tree.strip_prefix('<') else {
            break;
        };
        let Some(close) = rest.find('>') else {
            break;
        };
        let tag = &rest[..close];
        let dom_tag = tag.starts_with(|ch: char| ch.is_ascii_lowercase())
            && tag.chars().all(|ch| ch.is_ascii_alphanumeric());
        let closing = format!("</{tag}>");
        match rest[close + 1..].strip_suffix(closing.as_str()) {
            Some(inner) if dom_tag => tree = inner.trim(),
            _ => break,
        }
    }
    let Some(element) = tree
        .strip_prefix('<')
        .and_then(|rest| rest.strip_prefix(owner))
        .and_then(|rest| rest.strip_suffix("/>"))
    else {
        return false;
    };
    (element.is_empty() || element.starts_with(char::is_whitespace)) && !element.contains('<')
}

/// Whether `source` holds `text` as a quoted attribute value:
/// `attr="text"`, `attr='text'` or `attr={"text"}` (any quote, any spacing).
fn attribute_value_names(source: &str, text: &str) -> bool {
    source.match_indices(text).any(|(idx, _)| {
        let before = source[..idx].trim_end();
        let after = source[idx + text.len()..].trim_start();
        let Some(quote) = before
            .chars()
            .next_back()
            .filter(|ch| matches!(ch, '"' | '\'' | '`'))
        else {
            return false;
        };
        if !after.starts_with(quote) {
            return false;
        }
        let before = before[..before.len() - 1].trim_end();
        let before = before.strip_suffix('{').unwrap_or(before).trim_end();
        before.ends_with('=') && !before.ends_with("==") && !before.ends_with("!=")
    })
}

/// Whether the test body can hand `text` to the rendered tree: a line that
/// holds JSX (`<Tag`, `<>`) and names it (a sibling element, a JSX prop), or
/// a line that quotes it exactly (`"9+"`) outside an `expect(` call (a prop
/// object built before `render`). The test's own name (`test("caps at 9+",`)
/// quotes a longer string and is not a supply.
fn test_supplies_text(body: &str, text: &str) -> bool {
    let quoted = ['"', '\'', '`'].map(|quote| format!("{quote}{text}{quote}"));
    body.lines().any(|line| {
        let holds_jsx = line.match_indices('<').any(|(idx, _)| {
            line[idx + 1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '>')
        });
        (holds_jsx && line.contains(text))
            || (!line.contains("expect(") && quoted.iter().any(|q| line.contains(q.as_str())))
    })
}

fn is_testing_library_source(source: &str) -> bool {
    source.starts_with("@testing-library/")
}

#[derive(Debug, PartialEq, Eq)]
enum QueryReceiver {
    Screen,
    Bare,
}

#[derive(Debug, PartialEq, Eq)]
struct ScreenQuery<'a> {
    receiver: QueryReceiver,
    name: &'a str,
    text: String,
}

/// `screen.getByText("9+")`, `await screen.findByRole("button", { name: "Go" })`,
/// optionally followed by a member read (`.textContent`). `None` for any other
/// shape.
fn parse_screen_query(observed: &str) -> Option<ScreenQuery<'_>> {
    let mut rest = observed.trim();
    let mut awaited = false;
    if let Some(after) = rest.strip_prefix("await")
        && after.starts_with(char::is_whitespace)
    {
        rest = after.trim_start();
        awaited = true;
    }
    let (receiver, rest) = match rest.strip_prefix("screen.") {
        Some(after) => (QueryReceiver::Screen, after),
        None => (QueryReceiver::Bare, rest),
    };
    let name_end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    let is_text = THROWING_TEXT_QUERIES.contains(&name);
    let is_role = THROWING_ROLE_QUERIES.contains(&name);
    if !is_text && !is_role {
        return None;
    }
    // An unawaited `findBy*` is a pending promise: `expect(promise)` passes
    // whether or not it later rejects.
    if name.starts_with("find") && !awaited {
        return None;
    }
    let args_and_tail = rest[name_end..].strip_prefix('(')?;
    let (first, after_first) = string_literal_prefix(args_and_tail.trim_start())?;
    let after_first = after_first.trim_start();
    let (text, tail) = if is_text {
        (first, after_first.strip_prefix(')')?)
    } else {
        // `getByRole(<role>, { name: <literal> })`, nothing else.
        let options = after_first.strip_prefix(',')?.trim_start();
        let options = options.strip_prefix('{')?.trim_start();
        let options = options.strip_prefix("name")?.trim_start();
        let options = options.strip_prefix(':')?.trim_start();
        let (name_text, after_name) = string_literal_prefix(options)?;
        let after_name = after_name.trim_start();
        let after_name = after_name.strip_prefix(',').unwrap_or(after_name);
        let after_name = after_name.trim_start().strip_prefix('}')?.trim_start();
        let after_name = after_name.strip_prefix(',').unwrap_or(after_name);
        (name_text, after_name.trim_start().strip_prefix(')')?)
    };
    if text.trim().is_empty() || text != collapse_whitespace(&text) {
        return None;
    }
    // Only a plain member read may follow (`.textContent`); a call on the
    // element (`.closest(...)`) observes something else.
    let tail = tail.trim();
    let tail_ok = tail.is_empty()
        || tail.strip_prefix('.').is_some_and(|member| {
            !member.is_empty()
                && member
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
        });
    tail_ok.then_some(ScreenQuery {
        receiver,
        name,
        text,
    })
}

/// A quoted string literal at the start of `text` (no template
/// substitutions, no escapes) and the text after it.
fn string_literal_prefix(text: &str) -> Option<(String, &str)> {
    let quote = text
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\'' | '`'))?;
    let body = &text[1..];
    let end = body.find(quote)?;
    let value = &body[..end];
    if value.contains('\\') || (quote == '`' && value.contains("${")) {
        return None;
    }
    Some((value.to_string(), &body[end + 1..]))
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `const { getByText } = render(` (or `let`) in the test body.
fn destructured_from_render(body: &str, query: &str) -> bool {
    body.match_indices("= render(").any(|(idx, _)| {
        let before = body[..idx].trim_end();
        let Some(pattern) = before.strip_suffix('}') else {
            return false;
        };
        pattern.rfind('{').is_some_and(|open| {
            pattern[open + 1..]
                .split(',')
                .any(|binding| binding.trim() == query)
        })
    })
}

/// The texts a JSX line can render: quoted string literals that are not an
/// attribute value (`className="x"`), and JSX text children (`>9+<`), each
/// trimmed and whitespace-collapsed as Testing Library's default normalizer
/// does. `None` when a literal on the line is unreadable (an escape, a
/// template substitution, an apostrophe in JSX text): its texts are unknown,
/// which is not the same as rendering nothing.
fn rendered_texts(line: &str) -> Option<Vec<String>> {
    let mut texts = Vec::new();
    let bytes = line.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let ch = bytes[idx];
        if matches!(ch, b'"' | b'\'' | b'`') {
            // A quote right after a word character is an apostrophe in JSX
            // text (`Don't`), not a literal: the line's texts are unknown.
            if line[..idx]
                .chars()
                .next_back()
                .is_some_and(|before| before.is_alphanumeric() || before == '_')
            {
                return None;
            }
            let (value, rest) = string_literal_prefix(&line[idx..])?;
            let attribute = line[..idx].trim_end().ends_with('=');
            if !attribute {
                let value = collapse_whitespace(&value);
                if !value.is_empty() {
                    texts.push(value);
                }
            }
            idx = line.len() - rest.len();
            continue;
        }
        if ch == b'>'
            && let Some(close) = line[idx + 1..].find(['<', '{'])
        {
            let segment = collapse_whitespace(&line[idx + 1..idx + 1 + close]);
            if !segment.is_empty()
                && !segment.contains(['"', '\'', '`', '}', ';', '(', ')', '?', ':', '='])
            {
                texts.push(segment);
            }
        }
        idx += 1;
    }
    Some(texts)
}

fn count_of(texts: &[String], text: &str) -> usize {
    texts.iter().filter(|candidate| *candidate == text).count()
}

#[cfg(test)]
#[path = "rtl_screen_query_tests.rs"]
mod tests;
