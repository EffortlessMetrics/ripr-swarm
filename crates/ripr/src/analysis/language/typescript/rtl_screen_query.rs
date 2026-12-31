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
//! The credit is fail-closed. RIPR-SPEC-0243 rule 7a lists its conditions:
//! one literal query, a render of nothing but the owner, literal props that
//! select the changed arm (`rtl_screen_query_arm.rs`), nothing in the test
//! that can rewrite the page (`rtl_screen_query_page.rs`), and no other
//! source for the text or accessible name. Every other shape keeps its
//! existing reading.

use super::*;
use oxc_ast::ast::{Expression, JSXAttributeItem, JSXAttributeName, JSXChild, JSXElement, Program};
use oxc_ast_visit::Visit;

/// Single-element queries that throw (`getBy*`) or reject (`findBy*`) when no
/// element, or more than one, matches.
const THROWING_TEXT_QUERIES: [&str; 2] = ["getByText", "findByText"];
const THROWING_ROLE_QUERIES: [&str; 2] = ["getByRole", "findByRole"];

/// The credited screen-query pins for one change.
pub(crate) fn ts_rtl_screen_query_facts(
    probe_family: &ProbeFamily,
    line_text: &str,
    old_line_text: Option<&str>,
    lone_replacement: bool,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> PinFacts {
    let mut facts = PinFacts::default();
    // Arm selection reads the new owner source for both sides. An edit that
    // also drops `n = 9` rendered another arm before (Devin on #18729).
    if !lone_replacement {
        return facts;
    }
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
    // Testing Library joins an element's own text nodes, so split text
    // (`<span>9{"+"}</span>`) renders the literal unspelled. A `return` that is
    // not the owner's own may never run, and an owner that names `document`
    // can write the text itself (reviews of #18729).
    if !draws_one_tree(owner_source) || names_word(owner_source, "document") {
        return facts;
    }
    // An edit that changes more than rendered text (an added attribute or
    // expression) can supply the literal some other way.
    let (Some(old_scan), Some(new_scan)) = (scan_line(old_line_text), scan_line(line_text)) else {
        return facts;
    };
    if old_scan.skeleton != new_scan.skeleton {
        return facts;
    }
    let (old_texts, new_texts) = (&old_scan.texts, &new_scan.texts);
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
        let imported = |name: &str| {
            test.imports_in_file.iter().any(|import| {
                is_testing_library_source(&import.source)
                    && !import.namespace
                    && import.local == name
                    && import.imported.as_deref() == Some(name)
            })
        };
        // Every render in the body must be Testing Library's own: a
        // project `render` (`../test-utils`) can wrap the tree in providers
        // that put the queried text on screen (Graphite on #18729).
        if !imported("render")
            || test.body_text.contains("rerender(")
                && !destructured_from_render(&test.body_text, "rerender")
        {
            continue;
        }
        let mut plain_lines = None;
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
                QueryReceiver::Screen => imported("screen"),
                // `lines_after_only_renders` refuses a reassigned query.
                QueryReceiver::Bare => destructured_from_render(&test.body_text, query.name),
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
            // observes nothing on the run that skips it, and a test that
            // writes the page itself can supply the text.
            if !plain_lines
                .get_or_insert_with(|| page::lines_after_only_renders(test))
                .contains(&assertion.line)
            {
                continue;
            }
            let old_count = count_of(old_texts, &query.text);
            let new_count = count_of(new_texts, &query.text);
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
            let (present, absent, scan) = if old_count == 1 {
                (old_line_text, line_text, &old_scan)
            } else {
                (line_text, old_line_text, &new_scan)
            };
            // Unless the changed text is the whole name of an element with the
            // queried role, other elements can supply the name on both sides
            // (`<span>Save</span><span>now</span>`; Devin on #18729), as can a
            // second text the edit changes.
            if let Some(role) = &query.role
                && (std::iter::zip(old_texts, new_texts)
                    .filter(|(old, new)| old != new)
                    .count()
                    != 1
                    || !std::iter::zip(&scan.texts, &scan.roles)
                        .any(|(text, named)| *text == query.text && *named == Some(role)))
            {
                continue;
            }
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
    // A text query cannot see an edit inside a tag (`href`, `disabled`).
    let old_line_text = old_line_text?;
    if outside_tags(old_line_text)? == outside_tags(line_text)? {
        return None;
    }
    let scan = scan_line(line_text).unwrap_or_default();
    let old_texts = scan_line(old_line_text).unwrap_or_default().texts;
    // Name a text the edit adds and renders once, alone in its element: a
    // removed text is not on screen after the edit, and `getByText` throws on
    // two matches and misses part of `Total: {n}` (reviews of #18729).
    // Anything else gets the generic advice.
    let changed = std::iter::zip(&scan.texts, &scan.whole)
        .find(|(text, whole)| {
            **whole && count_of(&scan.texts, text) == 1 && count_of(&old_texts, text) == 0
        })
        .map(|(text, _)| text);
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
    body.match_indices(name).any(|(idx, _)| {
        let before = body[..idx].chars().next_back();
        let after = body[idx + name.len()..].chars().next();
        if before.is_some_and(|ch| is_ident(ch) || ch == '.') || after.is_some_and(is_ident) {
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
pub(crate) fn testing_library_names_rebound(program: &Program<'_>, source: &str) -> bool {
    // Imports, comments and string contents never bind a name; template
    // substitutions run as code and stay readable.
    let mut inert = InertSpans(
        program
            .comments
            .iter()
            .map(|comment| comment.span)
            .collect(),
    );
    inert.visit_program(program);
    let mut code = source.as_bytes().to_vec();
    for byte in inert
        .0
        .iter()
        .flat_map(|span| span.start as usize..span.end as usize)
    {
        if code[byte] != b'\n' {
            code[byte] = b' ';
        }
    }
    let code = String::from_utf8_lossy(&code);
    // A module mock (`vi.mock("@testing-library/react", ..)`) replaces the
    // imports themselves; its specifier is a string, so read it raw.
    mocks_rendering_module(source)
        || writes_document(&code)
        || rebound_in_body(&code, "screen", '.')
        || rebound_in_body(&code, "render", '(')
        || member_written(&code, "screen")
}

struct InertSpans(Vec<oxc_span::Span>);

impl<'a> Visit<'a> for InertSpans {
    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        self.0.push(import.span);
    }
    fn visit_string_literal(&mut self, text: &oxc_ast::ast::StringLiteral<'a>) {
        self.0.push(text.span);
    }
    fn visit_template_element(&mut self, text: &oxc_ast::ast::TemplateElement<'a>) {
        self.0.push(text.span);
    }
}

/// How often `text` holds `name` as a whole identifier.
fn word_count(text: &str, name: &str) -> usize {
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

/// Whether the owner function `source` draws one tree of unjoined texts: its
/// only `return` is a statement of its own body, not of a callback or an
/// `if`, and no element joins text from more than one piece: a text run or
/// `{...}` container beside any other child (`<span>9{"+"}</span>`). A string
/// or comment naming `return`, or an unreadable owner, withholds.
fn draws_one_tree(source: &str) -> bool {
    let allocator = Allocator::default();
    let text = format!("({source})");
    let parsed = Parser::new(&allocator, &text, SourceType::tsx()).parse();
    let mut joins = JoinedText(!parsed.errors.is_empty());
    joins.visit_program(&parsed.program);
    let Some(Statement::ExpressionStatement(owner)) = parsed.program.body.first() else {
        return false;
    };
    let statements = match owner.expression.get_inner_expression() {
        Expression::ArrowFunctionExpression(arrow) => &arrow.body.statements[..],
        Expression::FunctionExpression(function) => function
            .body
            .as_ref()
            .map_or(&[][..], |body| &body.statements[..]),
        _ => return false,
    };
    let is_return = |statement: &Statement<'_>| matches!(statement, Statement::ReturnStatement(_));
    !joins.0 && word_count(source, "return") == 1 && statements.iter().any(is_return)
}

struct JoinedText(bool);

impl<'a> Visit<'a> for JoinedText {
    fn visit_jsx_children(&mut self, children: &oxc_allocator::Vec<'a, JSXChild<'a>>) {
        let mut pieces = 0;
        let mut elements = false;
        for child in children {
            match child {
                JSXChild::Text(text) => pieces += usize::from(!text.value.trim().is_empty()),
                JSXChild::Element(_) | JSXChild::Fragment(_) => elements = true,
                _ => pieces += 1,
            }
        }
        self.0 |= pieces > 1 || (pieces == 1 && elements);
        oxc_ast_visit::walk::walk_jsx_children(self, children);
    }
}

/// Whether a line other than an assertion names `document`: a helper or an
/// earlier test can leave text on the page that this test then finds.
fn writes_document(code: &str) -> bool {
    code.lines().any(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("await ").unwrap_or(line);
        !line.starts_with("expect(") && names_word(line, "document")
    })
}

/// Whether a module-mock call names Testing Library or the React runtime
/// that renders the owner (`react`, `react/jsx-dev-runtime`, `react-dom`),
/// also as `vi.mock(import("react"), ..)` or `vi.mock<T>("react", ..)`.
fn mocks_rendering_module(source: &str) -> bool {
    ["ock(", "ock<", "ockModule("].iter().any(|call| {
        source.match_indices(call).any(|(idx, _)| {
            let mut rest = &source[idx + call.len()..];
            if *call == "ock<" {
                rest = rest.split_once(">(").map_or("", |(_, rest)| rest);
            }
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("import(").unwrap_or(rest).trim_start();
            let specifier = rest
                .trim_start_matches(['"', '\'', '`'])
                .split(['"', '\'', '`'])
                .next()
                .unwrap_or_default();
            is_testing_library_source(specifier)
                || matches!(specifier.split('/').next(), Some("react" | "react-dom"))
        })
    })
}

/// Whether `code` assigns a member of `name` (`screen.getByText = () => x`,
/// `screen.getByText ||= f`): every read still goes through `name.`, but
/// the query no longer is Testing Library's.
fn member_written(code: &str, name: &str) -> bool {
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
    /// The role a `ByRole` query names.
    role: Option<String>,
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
    let name_end = rest.find(|ch: char| !is_ident(ch)).unwrap_or(rest.len());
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
    let (role, text, tail) = if is_text {
        (None, first, after_first.strip_prefix(')')?)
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
        let tail = after_name.trim_start().strip_prefix(')')?;
        (Some(first), name_text, tail)
    };
    if text.trim().is_empty() || text != collapse_whitespace(&text) {
        return None;
    }
    // Only a plain member read may follow (`.textContent`); a call on the
    // element (`.closest(...)`) observes something else.
    let tail = tail.trim();
    let tail_ok = tail.is_empty()
        || tail
            .strip_prefix('.')
            .is_some_and(|member| !member.is_empty() && member.chars().all(is_ident));
    tail_ok.then_some(ScreenQuery {
        receiver,
        name,
        role,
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

fn is_ident(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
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

/// A JSX line's rendered texts and its skeleton: the line with each
/// rendered text replaced by a placeholder, so two lines that differ only in
/// the text they render have equal skeletons.
#[derive(Default)]
struct LineScan {
    texts: Vec<String>,
    /// For each text, the role of the element whose whole name it is.
    roles: Vec<Option<&'static str>>,
    /// For each text, whether it is all the text its element holds.
    whole: Vec<bool>,
    skeleton: String,
}

/// Reads a self-contained statement line: JSX text children and the string
/// literals a child container can render, never a condition's operand or an
/// attribute value. Each text is whitespace-collapsed as Testing Library's
/// default normalizer does. `None` when the line does not parse alone or
/// holds a text that is not its spelling (an escape, a template
/// substitution, a quote such as `Don't` in JSX text): the texts are then
/// unknown, not empty.
fn scan_line(line: &str) -> Option<LineScan> {
    const PREFIX: &str = "()=>{";
    let allocator = Allocator::default();
    let source = format!("{PREFIX}{line}\n}}");
    let parsed = Parser::new(&allocator, &source, SourceType::tsx()).parse();
    let mut found = RenderedTexts::default();
    found.visit_program(&parsed.program);
    if !parsed.errors.is_empty() || found.unreadable {
        return None;
    }
    let mut scan = LineScan::default();
    let mut from = PREFIX.len();
    for (span, role, whole) in found.spans {
        let (start, end) = (span.start as usize, span.end as usize);
        let text = collapse_whitespace(source[start..end].trim_matches(['"', '\'', '`']));
        if text.is_empty() {
            continue;
        }
        if text.contains(['\\', '"', '\'', '`']) {
            return None;
        }
        scan.skeleton.push_str(&source[from..start]);
        scan.skeleton.push('\u{1}');
        from = end;
        scan.texts.push(text);
        scan.roles.push(role);
        scan.whole.push(whole);
    }
    scan.skeleton.push_str(&source[from..]);
    Some(scan)
}

/// The statement `line` without its JSX tags. `None` when it does not parse
/// alone.
fn outside_tags(line: &str) -> Option<String> {
    let allocator = Allocator::default();
    let source = format!("()=>{{{line}\n}}");
    let parsed = Parser::new(&allocator, &source, SourceType::tsx()).parse();
    let mut tags = Tags(Vec::new());
    tags.visit_program(&parsed.program);
    let mut code = source.clone();
    for span in tags.0.iter().rev() {
        code.replace_range(span.start as usize..span.end as usize, "<>");
    }
    parsed.errors.is_empty().then_some(code)
}

struct Tags(Vec<oxc_span::Span>);

impl<'a> Visit<'a> for Tags {
    fn visit_jsx_opening_element(&mut self, tag: &oxc_ast::ast::JSXOpeningElement<'a>) {
        self.0.push(tag.span);
    }
    fn visit_jsx_closing_element(&mut self, tag: &oxc_ast::ast::JSXClosingElement<'a>) {
        self.0.push(tag.span);
    }
}

#[derive(Default)]
struct RenderedTexts {
    spans: Vec<(oxc_span::Span, Option<&'static str>, bool)>,
    /// The enclosing element's role, and whether any enclosing element can
    /// hide or rename its content.
    role: Option<&'static str>,
    opaque: bool,
    /// Whether the enclosing element holds more text than one child.
    shared: bool,
    unreadable: bool,
}

impl RenderedTexts {
    fn push(&mut self, span: oxc_span::Span) {
        self.spans
            .push((span, self.role.filter(|_| !self.opaque), !self.shared));
    }

    /// The literals `value` can evaluate to as a JSX child.
    fn leaves(&mut self, value: &Expression<'_>) {
        match value {
            Expression::ParenthesizedExpression(inner) => self.leaves(&inner.expression),
            Expression::ConditionalExpression(arms) => {
                self.leaves(&arms.consequent);
                self.leaves(&arms.alternate);
            }
            Expression::LogicalExpression(and) if and.operator.is_and() => self.leaves(&and.right),
            Expression::StringLiteral(text) => self.push(text.span),
            Expression::TemplateLiteral(text) if text.expressions.is_empty() => {
                self.push(text.span);
            }
            Expression::TemplateLiteral(_) => self.unreadable = true,
            Expression::JSXElement(element) => self.visit_jsx_element(element),
            Expression::JSXFragment(fragment) => self.visit_jsx_fragment(fragment),
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for RenderedTexts {
    fn visit_jsx_element(&mut self, element: &JSXElement<'a>) {
        let (role, opaque, shared) = (self.role, self.opaque, self.shared);
        let opening = &element.opening_element;
        let has = |name: &str| opening.attributes.iter().any(|item| named(item, &[name]));
        let tag = opening.name.to_string();
        self.role = match tag.as_str() {
            "button" => Some("button"),
            "a" if has("href") => Some("link"),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some("heading"),
            _ => role,
        };
        const PLAIN: [&str; 6] = ["className", "type", "href", "key", "disabled", "onClick"];
        const CONTAINERS: [&str; 15] = [
            "div", "span", "p", "section", "article", "main", "header", "footer", "nav", "form",
            "ul", "ol", "li", "strong", "em",
        ];
        self.opaque |= self.role == role && !CONTAINERS.contains(&tag.as_str())
            || !opening.attributes.iter().all(|item| named(item, &PLAIN));
        self.visit_jsx_children(&element.children);
        (self.role, self.opaque, self.shared) = (role, opaque, shared);
    }

    fn visit_jsx_children(&mut self, children: &oxc_allocator::Vec<'a, JSXChild<'a>>) {
        // An element that holds nothing (an icon) adds nothing to the name.
        let names = |child: &&JSXChild<'a>| match child {
            JSXChild::Text(text) => !text.value.trim().is_empty(),
            JSXChild::Element(element) => {
                !element.children.is_empty()
                    || !(element.opening_element.attributes.iter())
                        .all(|item| named(item, &["aria-hidden", "className"]))
            }
            _ => true,
        };
        if children.iter().filter(names).count() > 1 {
            self.role = None;
        }
        let holds_text = |child: &&JSXChild<'a>| {
            names(child) && !matches!(child, JSXChild::Element(_) | JSXChild::Fragment(_))
        };
        self.shared = children.iter().filter(holds_text).count() > 1;
        for child in children {
            match child {
                JSXChild::Text(text) => self.push(text.span),
                JSXChild::Element(element) => self.visit_jsx_element(element),
                JSXChild::Fragment(fragment) => self.visit_jsx_fragment(fragment),
                JSXChild::ExpressionContainer(held) => {
                    if let Some(value) = held.expression.as_expression() {
                        self.leaves(value);
                    }
                }
                JSXChild::Spread(_) => self.unreadable = true,
            }
        }
    }
}

/// Whether `item` is a plain attribute with one of `names`.
fn named(item: &JSXAttributeItem<'_>, names: &[&str]) -> bool {
    matches!(item, JSXAttributeItem::Attribute(attribute)
        if matches!(&attribute.name, JSXAttributeName::Identifier(name) if names.contains(&name.name.as_str())))
}

/// Each call of a render-like function in `text`: an identifier containing
/// `render` (any case) followed by `(`, with the index of that `(`.
fn render_like_calls(text: &str) -> Vec<(&str, usize)> {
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
        if before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')) {
            return false;
        }
        let rest = &source[idx + 1..];
        let end = rest
            .find(|ch: char| {
                !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '.'))
            })
            .unwrap_or(rest.len());
        let name = &rest[..end];
        name != owner
            && (name.starts_with(char::is_uppercase)
                || (name.contains('.') && name.starts_with(char::is_alphabetic)))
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
    let is_name =
        |ch: char| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '-' | '.');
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
#[path = "rtl_screen_query_page.rs"]
mod page;
pub(crate) use page::unknown_code_outside_tests;

#[cfg(test)]
#[path = "rtl_screen_query_tests.rs"]
mod tests;
