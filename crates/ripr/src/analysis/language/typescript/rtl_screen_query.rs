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
//!   renders the owner as a JSX element (`<Owner .../>`, no alias);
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
//!   owner source; the test body names it on no JSX line and quotes it exactly only inside
//!   `expect(` lines. A literal for
//!   another arm (`"3"` while the edit moves the
//!   `"9+"` arm) is not credited;
//! - the edit changes rendered text only: both lines are readable, they are
//!   the same once every rendered text is blanked, and every occurrence of the
//!   literal on each line is rendered text, never an attribute value such as
//!   `aria-label="Save"`, which names a `ByRole` element without rendering
//!   text;
//! - nothing but the owner can render text into the queried document: every
//!   `render(`/`rerender(` call in the test body renders one JSX tree made of
//!   the owner element (props only string, number, boolean or `null`
//!   literals, never decoded) and attribute-free lowercase DOM wrappers with no
//!   text or expression children; any other render-like call in the body
//!   (`renderWithProviders(`, a `wrapper` option) and any render outside the
//!   file's test bodies (a setup hook, a helper) withholds the credit;
//! - every rendered owner element's literal props decide the conditional
//!   on the changed line: the literal's arm is selected on the side that
//!   renders it, and a plain literal is selected on the other side (see
//!   `rtl_screen_query_arm.rs`). Another arm that is a constant, arithmetic
//!   or a helper call can render the same text while the props skip the
//!   changed arm;
//! - the owner source opens no JSX element of another component (`<Legend />`,
//!   `<motion.div>`): a child can render the literal while the test's props
//!   skip the changed arm;
//! - the assertion runs unconditionally, the changed line is the owner's
//!   only `return`, no owner element joins text from several pieces
//!   (`<span>9{"+"}</span>`), and no `aria-labelledby` names a `ByRole`
//!   element (CodeRabbit on #18729; RIPR-SPEC-0243 rule 7a).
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
    // A child component can render the literal while the test's props skip
    // the changed arm; its text is not in the owner source.
    if renders_other_component(owner_source, &owner.name) {
        return facts;
    }
    // JSX decodes character references in text and attribute strings
    // (`aria-label="Save&#32;now"`, `9&#43;`), so the source spelling is not
    // the rendered text or accessible name (CodeRabbit on #18729).
    if [old_line_text, line_text, owner_source]
        .iter()
        .any(|text| has_character_reference(text))
    {
        return facts;
    }
    // Testing Library joins an element's own text nodes, so text split
    // across pieces (`<span>9{"+"}</span>`) renders the literal without
    // spelling it (CodeRabbit on #18729).
    if owner_text_is_fragmented(owner_source) {
        return facts;
    }
    // Another `return` (`if (FLAG) return <b>{"9" + "+"}</b>;`) can render
    // the literal while the changed line never runs (sweep on #18729).
    if !returns_once(owner_source) {
        return facts;
    }
    // An unreadable literal on either line leaves its texts unknown, and an
    // edit that changes more than rendered text (an added attribute or
    // expression) can supply the literal some other way.
    let (Some(old_scan), Some(new_scan)) = (scan_line(old_line_text), scan_line(line_text)) else {
        return facts;
    };
    if old_scan.skeleton != new_scan.skeleton {
        return facts;
    }
    let (old_texts, new_texts) = (old_scan.texts, new_scan.texts);
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if !super::jsx_render::contains_jsx_element_name(&test.file, &test.body_text, &owner.name)
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || test.screen_query_unsafe_in_file
        {
            continue;
        }
        let Some(owner_props) = owner_render_props(&test.body_text, &owner.name) else {
            continue;
        };
        let screen_imported = test.imports_in_file.iter().any(|import| {
            is_testing_library_source(&import.source)
                && !import.namespace
                && import.local == "screen"
                && import.imported.as_deref() == Some("screen")
        });
        // Every render in the body must be Testing Library's own: a
        // project `render` (`../test-utils`) can wrap the tree in providers
        // that put the queried text on screen (Graphite on #18729).
        let render_imported = test.imports_in_file.iter().any(|import| {
            is_testing_library_source(&import.source)
                && !import.namespace
                && import.local == "render"
                && import.imported.as_deref() == Some("render")
        }) && (!test.body_text.contains("rerender(")
            || destructured_from_render(&test.body_text, "rerender"));
        if !render_imported {
            continue;
        }
        for assertion in &test.assertions {
            let Some(observed) = assertion.observed_expression.as_deref() else {
                continue;
            };
            let Some(query) = parse_screen_query(observed) else {
                continue;
            };
            let receiver_ok = match query.receiver {
                // A rebinding of `screen` or `render` anywhere in the file
                // (comments and strings aside) already set
                // `screen_query_unsafe_in_file`.
                QueryReceiver::Screen => screen_imported,
                // A `let` destructure can be reassigned before the
                // assertion (`getByText = () => document.body`).
                QueryReceiver::Bare => {
                    destructured_from_render(&test.body_text, query.name)
                        && bare_query_bound_once(&test.body_text, query.name)
                }
            };
            if !receiver_ok {
                continue;
            }
            // `aria-labelledby` names an element from other elements' text,
            // so the queried name need not be spelled anywhere.
            if THROWING_ROLE_QUERIES.contains(&query.name)
                && (owner_source.contains("aria-labelledby")
                    || test.body_text.contains("aria-labelledby"))
            {
                continue;
            }
            // An assertion the test can skip (`if (flag) { expect(..) }`)
            // observes nothing on the run that skips it.
            if !assertion_runs_unconditionally(test, assertion.line) {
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
            // Every spelling of the literal on either line must be rendered
            // text: an attribute value (`aria-label="Save"`) names the element
            // for a `ByRole` query without counting as rendered text.
            // Compare whitespace-collapsed text: Testing Library's default
            // normalizer collapses runs in node text and accessible names, so
            // `aria-label="Save  now"` still names the element "Save now".
            let spellings = |text: &str| {
                collapse_whitespace(text)
                    .matches(query.text.as_str())
                    .count()
            };
            if spellings(old_line_text) != old_count || spellings(line_text) != new_count {
                continue;
            }
            // The literal must be rendered only by the changed line: any other
            // occurrence in the owner could still render it after the edit.
            if spellings(owner_source) != spellings(line_text) {
                continue;
            }
            // A literal the test itself supplies (a sibling element in the
            // rendered JSX, or a prop value built before `render`) may be on
            // screen on both sides of the edit.
            if test_supplies_text(&test.body_text, &query.text) {
                continue;
            }
            // Another arm on the changed line (a constant, `n + "+"`, a
            // helper call) can render the literal while the test's props
            // skip the changed arm: every rendered owner must select the
            // literal's arm on one side and a plain literal on the other.
            let (present, absent) = if old_count == 1 {
                (old_line_text, line_text)
            } else {
                (line_text, old_line_text)
            };
            if old_count.max(new_count) != 1
                || !arm::literal_arm_selected(
                    present,
                    absent,
                    &query.text,
                    &owner_props,
                    owner_source,
                )
            {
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
    let new_texts = rendered_texts(line_text).unwrap_or_default();
    let old_texts = old_line_text.and_then(rendered_texts).unwrap_or_default();
    // Name a text the edit adds and renders once: a removed text is not on
    // screen after the edit, and `getByText` throws on two matches
    // (CodeRabbit on #18729). Anything else gets the generic advice.
    let changed = new_texts
        .iter()
        .find(|text| count_of(&new_texts, text) == 1 && count_of(&old_texts, text) == 0);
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

/// Whether the test body can bind `name` (`screen`, `render`) to something
/// other than the Testing Library import: every use must be followed by
/// `use_char` (`screen.getBy..`, `render(`); a declaration, parameter or
/// destructuring of the name shadows the import.
fn rebound_in_body(body: &str, name: &str, use_char: char) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    body.match_indices(name).any(|(idx, _)| {
        let before = body[..idx].chars().next_back();
        let after = body[idx + name.len()..].chars().next();
        if before.is_some_and(|ch| is_ident(ch) || ch == '.') || after.is_some_and(is_ident) {
            return false;
        }
        // Inside a quoted string (`"screen"`) it is not a binding.
        if before.is_some_and(|ch| matches!(ch, '"' | '\'' | '`')) {
            return false;
        }
        after != Some(use_char)
    })
}

/// Whether anything in the test file outside its import statements can bind
/// `screen` or `render` to something other than the Testing Library import:
/// an enclosing `describe` callback, a module-level helper parameter or a
/// `vi.mock` factory key (`screen: {..}`). A test body alone does not show
/// those scopes (CodeRabbit on #18729).
pub(crate) fn testing_library_names_rebound(source: &str) -> bool {
    let mut code = String::with_capacity(source.len());
    let mut in_import = false;
    for raw in source.lines() {
        let mut line = raw;
        let trimmed = line.trim_start();
        if !in_import
            && trimmed
                .strip_prefix("import")
                .is_some_and(|rest| rest.starts_with([' ', '{', '"', '\'', '`']))
        {
            in_import = true;
        }
        if in_import {
            match import_end(line) {
                // Code after the import on the same line is still scanned
                // (`import {..} from "x"; describe(.., () => { const screen`).
                Some(end) => {
                    in_import = false;
                    line = &line[end..];
                }
                None if import_continuation(trimmed) => continue,
                // `import x = require("y");` or anything else unrecognised:
                // stop skipping and scan the line, which can only withhold.
                None => in_import = false,
            }
        }
        let line = blank_line_strings(line);
        // A `//` comment (`// render the badge`) is not a binding; strings
        // are already blanked, so a `//` in a URL literal is gone.
        code.push_str(
            line.split_once("//")
                .map_or(line.as_str(), |(code, _)| code),
        );
        code.push('\n');
    }
    let code = strip_block_comments(&code);
    // A module mock (`vi.mock("@testing-library/react", ..)`) replaces the
    // imports themselves; its specifier is a string, so read it raw.
    mocks_testing_library(source)
        || substitution_names_testing_library(source)
        || rebound_in_body(&code, "screen", '.')
        || rebound_in_body(&code, "render", '(')
        || member_written(&code, "screen")
}

/// Whether a template substitution (`${screen.getByText = f}`) names
/// `screen` or `render`: the string blanking hides substitutions, which run
/// as code, so any that names either withholds the credit.
fn substitution_names_testing_library(source: &str) -> bool {
    source.match_indices("${").any(|(idx, _)| {
        let end = container_close(source, idx + 1).unwrap_or(source.len());
        let expression = &source[idx + 2..end];
        // A comment or regex can hide a `}` from the brace match
        // (`${/* } */ screen.x = f}`), so any `/` withholds.
        expression.contains('/')
            || names_word(expression, "screen")
            || names_word(expression, "render")
    })
}

/// How often `text` holds `name` as a whole identifier.
fn word_count(text: &str, name: &str) -> usize {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    text.match_indices(name)
        .filter(|(idx, _)| {
            !text[..*idx].chars().next_back().is_some_and(is_ident)
                && !text[idx + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_ident)
        })
        .count()
}

fn names_word(text: &str, name: &str) -> bool {
    word_count(text, name) > 0
}

/// Whether `source` holds exactly one whole-word `return`: the changed
/// line's. A string or comment naming it can only withhold more.
fn returns_once(source: &str) -> bool {
    word_count(source, "return") == 1
}

/// Whether the destructured query `name` is bound once and never written:
/// every whole-word use in the body other than the one destructure is a
/// call (`getByText(`). A reassignment, a second declaration or a
/// parameter of that name can replace the query.
fn bare_query_bound_once(body: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    let code: String = body
        .lines()
        .map(|line| blank_line_strings(line) + "\n")
        .collect();
    let non_calls = code
        .match_indices(name)
        .filter(|(idx, _)| {
            let before = code[..*idx].chars().next_back();
            let after = code[idx + name.len()..].chars().next();
            !before.is_some_and(|ch| is_ident(ch) || ch == '.')
                && !after.is_some_and(is_ident)
                && !code[idx + name.len()..].trim_start().starts_with('(')
        })
        .count();
    non_calls == 1
}

/// Whether the assertion on file line `line` runs whenever the test body
/// does: its line starts with `expect(` (or `await expect(`) at the top
/// level of the test callback (one `(` of the registration call and one
/// `{` of the callback open), the statement before it is not a braceless
/// control keyword or an open operator, and no top-level `return` or
/// `throw` precedes it. `false` when the line cannot be located in the
/// body (a named callback joins its text after the call).
fn assertion_runs_unconditionally(test: &TypeScriptTest, line: usize) -> bool {
    let Some(offset) = line.checked_sub(test.line) else {
        return false;
    };
    let lines: Vec<String> = test
        .body_text
        .lines()
        .map(|line| {
            let blanked = blank_line_strings(line);
            blanked
                .split_once("//")
                .map_or(blanked.as_str(), |(code, _)| code)
                .to_string()
        })
        .collect();
    let Some(target) = lines.get(offset) else {
        return false;
    };
    let trimmed = target.trim_start();
    let starts_with_expect = trimmed.starts_with("expect(")
        || trimmed
            .strip_prefix("await")
            .is_some_and(|rest| rest.trim_start().starts_with("expect("));
    if !starts_with_expect {
        return false;
    }
    let before = strip_block_comments(&lines[..offset].join("\n"));
    // A regex literal (`/}/.test(x)`, `/>}</`) can hold braces the counter
    // would read as blocks; a `/` is known only as part of a whole JSX tag.
    if !slashes_only_in_jsx_tags(&before) {
        return false;
    }
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    let (mut parens, mut braces) = (0isize, 0isize);
    let mut top_level_exit = false;
    for (idx, ch) in before.char_indices() {
        match ch {
            '(' | '[' => parens += 1,
            ')' | ']' => parens -= 1,
            '{' => braces += 1,
            '}' => braces -= 1,
            _ => {}
        }
        let at_word = !before[..idx].chars().next_back().is_some_and(is_ident);
        if parens == 1 && braces == 1 && at_word {
            top_level_exit |= ["return", "throw"].iter().any(|word| {
                before[idx..].starts_with(word)
                    && !before[idx + word.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_ident)
            });
        }
    }
    if parens != 1 || braces != 1 || top_level_exit {
        return false;
    }
    // The statement before the assertion: text after the last `;`, `{` or
    // `}`. A braceless control keyword (`if (flag)`) or an open operator
    // (`flag &&`) makes the assertion conditional.
    let previous = before
        .rsplit([';', '{', '}'])
        .next()
        .unwrap_or_default()
        .trim();
    let control = [
        "if", "else", "for", "while", "do", "switch", "case", "default", "try", "catch", "finally",
        "with",
    ]
    .iter()
    .any(|word| {
        previous.starts_with(word)
            && !previous[word.len()..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
    });
    let open_operator = previous.ends_with(['&', '|', '?', ':', ',', '=', '(', '!', '+', '-']);
    !control && !open_operator
}

/// True when every `/` belongs to a closing tag `</Name>` or ends an opening
/// tag `<Name ...>` as `/>`, scanned tag by tag; any other slash (a regex,
/// a division) or a malformed tag reads as unknown.
fn slashes_only_in_jsx_tags(source: &str) -> bool {
    let bytes = source.as_bytes();
    let is_name =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b':');
    let mut idx = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'/' => return false,
            b'<' if bytes.get(idx + 1) == Some(&b'/') => {
                let mut end = idx + 2;
                while end < bytes.len() && is_name(bytes[end]) {
                    end += 1;
                }
                if end == idx + 2 || bytes.get(end) != Some(&b'>') {
                    return false;
                }
                idx = end + 1;
            }
            b'<' if bytes.get(idx + 1).is_some_and(u8::is_ascii_alphabetic) => {
                let Some(close) = bytes[idx..].iter().position(|&byte| byte == b'>') else {
                    return false;
                };
                let end = idx + close;
                if bytes[idx..end]
                    .iter()
                    .enumerate()
                    .any(|(at, &byte)| byte == b'/' && idx + at + 1 != end)
                {
                    return false;
                }
                idx = end + 1;
            }
            _ => idx += 1,
        }
    }
    true
}

/// Whether some element in `source` can join text from more than one
/// piece: a JSX text run or `{...}` container that is not the sole child
/// between an opening tag and a closing tag (`<span>9{"+"}</span>`,
/// `<p>9<b>x</b>+</p>`). Whitespace between pieces is ignored; a run after
/// a closing or self-closing tag that reads as code (`;`, `)`, `?`, `:`,
/// `,`, `return`) is not a child.
fn owner_text_is_fragmented(source: &str) -> bool {
    let bytes = source.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$';
    // Inside a children run any `<` opens a tag (`Submit</button>`); in
    // code it must not follow an identifier, so a generic (`useState<T>`)
    // is not read as an element.
    let opens_tag = |idx: usize| {
        bytes[idx] == b'<'
            && bytes
                .get(idx + 1)
                .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, b'/' | b'>'))
    };
    let tag_start_at = |idx: usize| opens_tag(idx) && (idx == 0 || !is_ident(bytes[idx - 1]));
    let mut run_ends = std::collections::BTreeSet::new();
    // Strings are not skipped here: a JSX text apostrophe (`Don't`) would
    // open one, and a tag read inside a string can only withhold more.
    let mut idx = 0;
    while idx < bytes.len() {
        if !tag_start_at(idx) && !run_ends.contains(&idx) {
            idx += 1;
            continue;
        }
        let Some(tag_end) = tag_close(source, idx) else {
            return true;
        };
        let tag = &source[idx..=tag_end];
        let opening = !tag.starts_with("</") && !tag.ends_with("/>");
        // The children run up to the next tag start, `{...}` containers
        // skipped whole.
        let mut cursor = tag_end + 1;
        while cursor < bytes.len() && !opens_tag(cursor) {
            cursor = if bytes[cursor] == b'{' {
                match container_close(source, cursor) {
                    Some(close) => close + 1,
                    None => return true,
                }
            } else {
                cursor + 1
            };
        }
        run_ends.insert(cursor);
        let run = &source[tag_end + 1..cursor];
        let next_closing = bytes.get(cursor + 1) == Some(&b'/');
        if opening {
            let pieces = merged_pieces(run);
            if pieces > 1 || (pieces == 1 && !next_closing) {
                return true;
            }
        } else {
            // Judge code against the text outside `{...}` containers: a
            // container's own `?`/`:` says nothing about its surroundings.
            let outside = without_containers(run);
            let code_like = outside.contains([';', ')', '(', '?', ':', ',', '='])
                || names_word(&outside, "return");
            if merged_pieces(run) > 0 && !code_like {
                return true;
            }
        }
        idx = tag_end + 1;
    }
    false
}

/// `run` with each `{...}` container removed (an unclosed one ends it).
fn without_containers(run: &str) -> String {
    let mut out = String::with_capacity(run.len());
    let mut idx = 0;
    while idx < run.len() {
        let Some(ch) = run[idx..].chars().next() else {
            break;
        };
        if ch == '{' {
            idx = container_close(run, idx).map_or(run.len(), |close| close + 1);
            out.push(' ');
            continue;
        }
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

/// The pieces of a JSX children run: each `{...}` container, and each
/// stretch of non-whitespace text between containers (words of one text
/// node count once).
fn merged_pieces(run: &str) -> usize {
    let mut pieces = 0usize;
    let mut text = false;
    let mut idx = 0;
    while idx < run.len() {
        let ch = run.as_bytes()[idx];
        if ch == b'{' {
            if text {
                pieces += 1;
                text = false;
            }
            pieces += 1;
            idx = container_close(run, idx).map_or(run.len(), |close| close + 1);
            continue;
        }
        if !ch.is_ascii_whitespace() {
            text = true;
        }
        idx += 1;
    }
    pieces + usize::from(text)
}

/// The index just past the string literal opening at `start` (or the end
/// of `source` when it never closes).
fn skip_string(source: &str, start: usize) -> usize {
    let quote = source.as_bytes()[start];
    let mut idx = start + 1;
    while idx < source.len() {
        match source.as_bytes()[idx] {
            b'\\' => idx += 2,
            byte if byte == quote => return idx + 1,
            _ => idx += 1,
        }
    }
    source.len()
}

/// The index of the `>` that ends the tag opening at `start`, skipping
/// attribute strings and `{...}` expressions.
fn tag_close(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut idx = start + 1;
    while idx < bytes.len() {
        match bytes[idx] {
            b'"' | b'\'' | b'`' => {
                idx = skip_string(source, idx);
                continue;
            }
            b'{' => idx = container_close(source, idx)?,
            b'>' => return Some(idx),
            _ => {}
        }
        idx += 1;
    }
    None
}

/// The index of the `}` that closes the `{` at `open`, skipping strings.
fn container_close(source: &str, open: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut idx = open;
    while idx < bytes.len() {
        match bytes[idx] {
            b'"' | b'\'' | b'`' => {
                idx = skip_string(source, idx);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
        idx += 1;
    }
    None
}

/// Whether a module-mock call names a Testing Library module.
fn mocks_testing_library(source: &str) -> bool {
    source.match_indices("ock(").any(|(idx, _)| {
        source[idx + "ock(".len()..]
            .trim_start()
            .trim_start_matches(['"', '\'', '`'])
            .starts_with("@testing-library/")
    })
}

/// Whether `code` assigns a member of `name` (`screen.getByText = () => x`,
/// `screen.getByText ||= f`): every read still goes through `name.`, but
/// the query no longer is Testing Library's.
fn member_written(code: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    let pattern = format!("{name}.");
    code.match_indices(pattern.as_str()).any(|(idx, _)| {
        if code[..idx]
            .chars()
            .next_back()
            .is_some_and(|ch| is_ident(ch) || ch == '.')
        {
            return false;
        }
        let member = &code[idx + pattern.len()..];
        let rest = member.trim_start_matches(is_ident).trim_start();
        let plain = rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>");
        plain
            || ["+=", "-=", "||=", "&&=", "??="]
                .iter()
                .any(|op| rest.starts_with(op))
    })
}

/// The byte offset just past the module specifier that closes an import on
/// `line` (`from "x"`, or a side-effect `import "x"`), and past a following
/// `;`. `None` when no specifier closes on this line.
fn import_end(line: &str) -> Option<usize> {
    let start = ["from", "import"]
        .iter()
        .filter_map(|keyword| {
            line.match_indices(keyword).find_map(|(idx, _)| {
                let after = line[idx + keyword.len()..].trim_start();
                after
                    .starts_with(['"', '\'', '`'])
                    .then(|| line.len() - after.len())
            })
        })
        .min()?;
    let quote = line[start..].chars().next()?;
    let close = start + 1 + line[start + 1..].find(quote)?;
    let rest = &line[close + 1..];
    let after_semicolon = rest.trim_start().strip_prefix(';');
    Some(after_semicolon.map_or(close + 1, |after| line.len() - after.len()))
}

/// Whether `line` can continue a multi-line import list: names, commas,
/// braces, `*`, `as` and `type` only.
fn import_continuation(line: &str) -> bool {
    line.chars().all(|ch| {
        ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '\t' | ',' | '{' | '}' | '*' | '_' | '$')
    })
}

/// `code` without its `/* ... */` comments; an unclosed one is kept, which
/// can only withhold more credit.
fn strip_block_comments(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(open) = rest.find("/*") {
        let Some(close) = rest[open + 2..].find("*/") else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

/// `line` with the contents of each string literal that closes on the same
/// line blanked (`test("shows on screen", ..)`), so a test title never reads
/// as a binding. An unclosed quote stops the blanking: the rest stays
/// visible, which can only withhold more credit.
fn blank_line_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.char_indices();
    while let Some((idx, ch)) = chars.next() {
        out.push(ch);
        if !matches!(ch, '"' | '\'' | '`') {
            continue;
        }
        let Some(len) = line[idx + 1..].find(ch) else {
            out.push_str(&line[idx + 1..]);
            break;
        };
        out.extend(std::iter::repeat_n(' ', len));
        out.push(ch);
        chars.nth(line[idx + 1..idx + 1 + len].chars().count());
    }
    out
}

/// Whether `text` holds an HTML character reference (`&#32;`, `&#x2B;`,
/// `&amp;`): `&`, an optional `#`, alphanumerics, then `;`.
fn has_character_reference(text: &str) -> bool {
    text.match_indices('&').any(|(idx, _)| {
        let rest = &text[idx + 1..];
        let rest = rest.strip_prefix('#').unwrap_or(rest);
        let name_len = rest
            .find(|ch: char| !ch.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        name_len > 0 && rest[name_len..].starts_with(';')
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
/// template substitution, an unpaired quote such as `Don't` in JSX text):
/// the line's texts are then unknown, not empty.
fn rendered_texts(line: &str) -> Option<Vec<String>> {
    scan_line(line).map(|scan| scan.texts)
}

/// A JSX line's rendered texts and its skeleton: the line with each
/// rendered text replaced by a placeholder, so two lines that differ only in
/// the text they render have equal skeletons.
struct LineScan {
    texts: Vec<String>,
    skeleton: String,
}

fn scan_line(line: &str) -> Option<LineScan> {
    const PLACEHOLDER: char = '\u{1}';
    let mut texts = Vec::new();
    let mut skeleton = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut idx = 0;
    // Inside an opening or closing tag (`<span data-x={"9+"}>`), with the
    // brace depth of attribute expressions: no literal there is rendered.
    let mut in_tag = false;
    let mut tag_braces = 0usize;
    while idx < bytes.len() {
        let ch = bytes[idx];
        if !in_tag
            && ch == b'<'
            && bytes
                .get(idx + 1)
                .is_some_and(|next| next.is_ascii_alphabetic() || *next == b'/')
        {
            in_tag = true;
            tag_braces = 0;
        } else if in_tag {
            match ch {
                b'{' => tag_braces += 1,
                b'}' => tag_braces = tag_braces.saturating_sub(1),
                b'>' if tag_braces == 0 => in_tag = false,
                _ => {}
            }
        }
        if matches!(ch, b'"' | b'\'' | b'`') {
            let (value, rest) = string_literal_prefix(&line[idx..])?;
            let end = line.len() - rest.len();
            let attribute = in_tag || line[..idx].trim_end().ends_with('=');
            let value = collapse_whitespace(&value);
            if attribute || value.is_empty() {
                skeleton.push_str(&line[idx..end]);
            } else {
                texts.push(value);
                skeleton.push(PLACEHOLDER);
            }
            idx = end;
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
                skeleton.push('>');
                skeleton.push(PLACEHOLDER);
                idx += 1 + close;
                continue;
            }
        }
        // Copy one whole character so a multi-byte character never splits.
        let width = line[idx..].chars().next().map_or(1, char::len_utf8);
        skeleton.push_str(&line[idx..idx + width]);
        idx += width;
    }
    Some(LineScan { texts, skeleton })
}

/// Each call of a render-like function in `text`: an identifier containing
/// `render` (any case) followed by `(`, with the index of that `(`.
fn render_like_calls(text: &str) -> Vec<(&str, usize)> {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    let mut calls = Vec::new();
    let mut idx = 0;
    while idx < text.len() {
        let Some(ch) = text[idx..].chars().next() else {
            break;
        };
        if !is_ident(ch) {
            idx += ch.len_utf8();
            continue;
        }
        let end = text[idx..]
            .find(|ch: char| !is_ident(ch))
            .map_or(text.len(), |len| idx + len);
        let ident = &text[idx..end];
        if ident.to_ascii_lowercase().contains("render") {
            let after = text[end..].trim_start();
            if after.starts_with('(') {
                calls.push((ident, text.len() - after.len()));
            }
        }
        idx = end;
    }
    calls
}

/// Whether the file calls a render-like function outside every test body
/// (a setup hook, a helper, module scope). `true` when a test body cannot be
/// located in `source`, so an unlocated body never hides a render.
pub(crate) fn renders_outside_test_bodies(source: &str, tests: &[TypeScriptTest]) -> bool {
    if render_like_calls(source).is_empty() {
        return false;
    }
    let mut bodies: Vec<&str> = tests
        .iter()
        .map(|test| test.body_text.as_str())
        .filter(|body| !body.trim().is_empty())
        .collect();
    bodies.sort_by_key(|body| std::cmp::Reverse(body.len()));
    bodies.dedup();
    let mut rest = source.to_string();
    for body in bodies {
        if !rest.contains(body) {
            return true;
        }
        rest = rest.replace(body, " ");
    }
    !render_like_calls(&rest).is_empty()
}

/// Whether `source` opens a JSX element of a component other than `owner`:
/// a capitalized or dotted tag name (`<Legend`, `<motion.div`) after a
/// character that cannot end an identifier, so a generic (`useState<Foo>`)
/// is not read as an element.
fn renders_other_component(source: &str, owner: &str) -> bool {
    source.match_indices('<').any(|(idx, _)| {
        let before = source[..idx].chars().next_back();
        if before.is_some_and(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$')) {
            return false;
        }
        let rest = &source[idx + 1..];
        let end = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.')))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        name != owner
            && (name.starts_with(|ch: char| ch.is_ascii_uppercase())
                || (name.contains('.') && name.starts_with(|ch: char| ch.is_ascii_alphabetic())))
    })
}

/// The literal props of every owner element the test body renders, when
/// every render-like call in the body is a plain `render(` or `rerender(` of
/// an owner-only JSX tree and at least one owner element is rendered. `None`
/// otherwise.
fn owner_render_props(body: &str, owner: &str) -> Option<Vec<arm::Props>> {
    let calls = render_like_calls(body);
    let mut props = Vec::new();
    for (ident, open) in calls {
        if !matches!(ident, "render" | "rerender") {
            return None;
        }
        let args = call_arguments(body, open)?;
        props.extend(owner_tree_props(args, owner)?);
    }
    (!props.is_empty()).then_some(props)
}

#[cfg(test)]
fn render_trees_are_owner_only(body: &str, owner: &str) -> bool {
    owner_render_props(body, owner).is_some()
}

/// The text between the `(` at `open` and its matching `)`. `None` when a
/// string is unterminated or the parentheses never balance.
fn call_arguments(text: &str, open: usize) -> Option<&str> {
    let start = open + 1;
    let mut depth = 0usize;
    let mut idx = start;
    while idx < text.len() {
        let ch = text[idx..].chars().next()?;
        match ch {
            '"' | '\'' | '`' => {
                let rest = &text[idx + 1..];
                idx = idx + 1 + rest.find(ch)? + 1;
                continue;
            }
            '(' | '{' | '[' => depth += 1,
            ')' if depth == 0 => return Some(&text[start..idx]),
            ')' | '}' | ']' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        idx += ch.len_utf8();
    }
    None
}

/// One JSX tree of the owner element and attribute-free lowercase DOM
/// wrappers, with no text or expression children and no second argument.
#[cfg(test)]
fn jsx_tree_is_owner_only(args: &str, owner: &str) -> bool {
    owner_tree_props(args, owner).is_some()
}

/// The literal props of each owner element in `args` when it is an
/// owner-only tree (see [`jsx_tree_is_owner_only`]); `None` otherwise.
fn owner_tree_props(args: &str, owner: &str) -> Option<Vec<arm::Props>> {
    // A trailing comma after the only argument is formatting (Prettier's
    // `trailingComma: "all"`), not a second argument.
    let args = args.trim();
    let mut rest = args.strip_suffix(',').unwrap_or(args).trim_end();
    if !rest.starts_with('<') {
        return None;
    }
    let mut props = Vec::new();
    while !rest.is_empty() {
        let after = rest.strip_prefix('<')?;
        rest = owner_only_tag(after, owner, &mut props)?.trim_start();
    }
    Some(props)
}

/// Reads one tag after its `<`; the text after its `>`. `None` for a tag
/// that is neither the owner nor an attribute-free lowercase DOM element, or
/// an owner prop that is not an inert literal.
fn owner_only_tag<'a>(
    after_lt: &'a str,
    owner: &str,
    props: &mut Vec<arm::Props>,
) -> Option<&'a str> {
    let is_name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '-' | '.');
    if let Some(rest) = after_lt.strip_prefix('>') {
        return Some(rest);
    }
    if let Some(rest) = after_lt.strip_prefix('/') {
        let rest = rest.trim_start();
        let end = rest.find('>')?;
        return rest[..end]
            .trim()
            .chars()
            .all(is_name)
            .then_some(&rest[end + 1..]);
    }
    let name_end = after_lt
        .find(|ch: char| !is_name(ch))
        .unwrap_or(after_lt.len());
    let name = &after_lt[..name_end];
    let is_owner = name == owner;
    let dom_tag = name.starts_with(|ch: char| ch.is_ascii_lowercase())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
    if !is_owner && !dom_tag {
        return None;
    }
    let mut rest = &after_lt[name_end..];
    let mut element = arm::Props::new();
    loop {
        rest = rest.trim_start();
        let end = rest.strip_prefix("/>").or_else(|| rest.strip_prefix('>'));
        if let Some(after) = end {
            if is_owner {
                props.push(element);
            }
            return Some(after);
        }
        if !is_owner {
            return None;
        }
        let attr_end = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':')))
            .unwrap_or(rest.len());
        if attr_end == 0 {
            return None;
        }
        let attr = &rest[..attr_end];
        rest = rest[attr_end..].trim_start();
        let value = if let Some(value) = rest.strip_prefix('=') {
            let value = value.trim_start();
            if value.starts_with(['"', '\'', '`']) {
                let (text, after) = string_literal_prefix(value)?;
                // JSX decodes a quoted prop (`n="&#49;0"` passes "10"), so
                // its spelling is not the value the owner receives.
                if has_character_reference(&text) {
                    return None;
                }
                rest = after;
                arm::JsValue::Str(text)
            } else {
                let inner = value.strip_prefix('{')?;
                let close = inner.find('}')?;
                let literal = arm::JsValue::literal(inner[..close].trim())?;
                rest = &inner[close + 1..];
                literal
            }
        } else {
            // A bare attribute (`<Badge open />`) passes `true`.
            arm::JsValue::Bool(true)
        };
        element.insert(attr.to_string(), value);
    }
}

fn count_of(texts: &[String], text: &str) -> usize {
    texts.iter().filter(|candidate| *candidate == text).count()
}

#[path = "rtl_screen_query_arm.rs"]
mod arm;

#[cfg(test)]
#[path = "rtl_screen_query_tests.rs"]
mod tests;
