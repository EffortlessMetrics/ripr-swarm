//! Probe-shape classification for the TypeScript preview adapter.

mod return_grouping;
pub(crate) use return_grouping::ungrouped_return_expression;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptProbeShape {
    pub(crate) family: ProbeFamily,
    pub(crate) delta: DeltaKind,
    pub(crate) specific: bool,
}

impl TypeScriptProbeShape {
    pub(crate) fn new(family: ProbeFamily, delta: DeltaKind) -> Self {
        Self {
            family,
            delta,
            specific: true,
        }
    }

    pub(crate) fn ambiguous_fallback() -> Self {
        Self {
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            specific: false,
        }
    }
}

/// Index of the `>` that closes a leading `<` type-parameter list, treating
/// `=>` as one token so a conditional or mapped type does not end early.
fn closing_angle_bracket(text: &str) -> Option<usize> {
    if !text.starts_with('<') {
        return None;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let bytes = text.as_bytes();
    let mut idx = 0usize;
    while idx < text.len() {
        if let Some(opener) = quote {
            let ch = text.get(idx..)?.chars().next()?;
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == opener {
                quote = None;
            }
            idx += ch.len_utf8();
            continue;
        }
        let ch = text.get(idx..)?.chars().next()?;
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                idx += 1;
            }
            '<' => {
                depth += 1;
                idx += 1;
            }
            '=' if depth > 0 && bytes.get(idx + 1) == Some(&b'>') => {
                idx += 2;
            }
            '>' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
                idx += 1;
            }
            _ => idx += ch.len_utf8(),
        }
    }
    None
}

/// Text that may follow a one-line method body's closing `}`: `;`, `,`, or an
/// end-of-line comment only.
fn one_line_method_suffix_allowed(rest: &str) -> bool {
    let rest = rest.trim_start();
    if rest.is_empty() {
        return true;
    }
    if let Some(after) = rest.strip_prefix(';') {
        return one_line_method_suffix_allowed(after);
    }
    if let Some(comment) = rest.strip_prefix("//") {
        return !comment.contains(['\n', '\r']);
    }
    if let Some(comment) = rest.strip_prefix("/*") {
        return comment
            .strip_suffix("*/")
            .is_some_and(|body| !body.contains("*/"));
    }
    false
}

/// Drop leading `@name` / `@ns.name(...)` decorators before a one-line method head.
fn strip_leading_decorators(text: &str) -> &str {
    let mut text = text.trim_start();
    while let Some(rest) = text.strip_prefix('@') {
        let rest = rest.trim_start();
        let mut consumed = 0usize;
        loop {
            let slice = rest.get(consumed..).unwrap_or_default();
            let ident_end = slice
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
                .unwrap_or(slice.len());
            if ident_end == 0 {
                return text;
            }
            consumed = consumed.saturating_add(ident_end);
            if rest.get(consumed..).unwrap_or_default().starts_with('.') {
                consumed += 1;
                continue;
            }
            break;
        }
        text = rest.get(consumed..).unwrap_or_default().trim_start();
        if text.starts_with('(')
            && let Some(end) = closing_delimiter(text, '(', ')')
        {
            text = text.get(end + 1..).unwrap_or_default().trim_start();
        }
    }
    text
}

/// Where a method's `{` body starts after an optional return-type annotation.
/// A return type may itself use braces (`: { ok: boolean } { return ... }`).
fn method_body_after_params(after_params: &str) -> Option<&str> {
    let mut rest = after_params.trim_start();
    if let Some(annotated) = rest.strip_prefix(':') {
        let annotated = annotated.trim_start();
        let body_start = type_annotation_then_body(annotated)?;
        rest = annotated.get(body_start..)?.trim_start();
    }
    rest.strip_prefix('{').map(|_| rest)
}

/// Byte offset in `annotated` (text after `:`) where the method body `{` starts.
fn type_annotation_then_body(annotated: &str) -> Option<usize> {
    let bytes = annotated.as_bytes();
    let mut angle = 0usize;
    let mut round = 0usize;
    let mut brace_depth = 0usize;
    let mut square = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut idx = 0usize;
    while idx < annotated.len() {
        if let Some(opener) = quote {
            let ch = annotated.get(idx..)?.chars().next()?;
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == opener {
                quote = None;
            }
            idx += ch.len_utf8();
            continue;
        }
        let ch = annotated.get(idx..)?.chars().next()?;
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                idx += 1;
            }
            '<' => {
                angle += 1;
                idx += 1;
            }
            '=' if bytes.get(idx + 1) == Some(&b'>') => {
                idx += 2;
            }
            '>' => {
                angle = angle.checked_sub(1)?;
                idx += 1;
            }
            '(' => {
                round += 1;
                idx += 1;
            }
            ')' => {
                round = round.checked_sub(1)?;
                idx += 1;
            }
            '[' => {
                square += 1;
                idx += 1;
            }
            ']' => {
                square = square.checked_sub(1)?;
                idx += 1;
            }
            '{' => {
                if angle == 0
                    && round == 0
                    && square == 0
                    && brace_depth == 0
                    && one_line_method_body_starts_here(annotated.get(idx..)?)
                {
                    return Some(idx);
                }
                brace_depth += 1;
                idx += 1;
            }
            '}' => {
                brace_depth = brace_depth.checked_sub(1)?;
                idx += 1;
            }
            _ => idx += ch.len_utf8(),
        }
    }
    None
}

fn one_line_method_body_starts_here(block: &str) -> bool {
    block
        .strip_prefix('{')
        .is_some_and(|inner| inner.trim_start().starts_with("return "))
}

/// Index of the delimiter that closes the `open` delimiter `text` starts with,
/// skipping quoted strings. `None` when it never closes.
fn closing_delimiter(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if let Some(opener) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == opener {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            c if c == open => depth += 1,
            c if c == close => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// The first statement of a one-line function body (`if (a > 1) { return 1 }`
/// out of `if (a > 1) { return 1 } return 0 }`), whole enough to parse on its
/// own. A line that is not a one-line function is returned unchanged; a body
/// whose first statement is not an `if` is the body without the function's
/// closing brace (#11487).
pub(crate) fn one_line_function_first_statement(line_text: &str) -> &str {
    let body = one_line_function_body(line_text);
    if body.len() == line_text.len() {
        return line_text;
    }
    let body = body.trim();
    if let Some(rest) = body.strip_prefix("if")
        && let rest = rest.trim_start()
        && rest.starts_with('(')
        && let Some(cond_end) = closing_delimiter(rest, '(', ')')
    {
        let after = rest.get(cond_end + 1..).unwrap_or_default().trim_start();
        let consequent_len = if after.starts_with('{') {
            closing_delimiter(after, '{', '}').map(|end| end + 1)
        } else {
            None
        };
        if let Some(len) = consequent_len {
            let consumed = body.len() - after.len() + len;
            return body.get(..consumed).unwrap_or(body);
        }
    }
    body.strip_suffix('}').map_or(body, str::trim_end)
}

/// The statement list of a function declared and closed on one line
/// (`export function f(a: number) { if (a > 1) { return 1 } return 0 }`), so
/// the changed statement is read the way it would be on its own line. The
/// parameter list is matched by parentheses (an annotation may hold braces),
/// and any other line shape comes back unchanged (#11487).
pub(crate) fn one_line_function_body(line_text: &str) -> &str {
    let mut text = line_text.trim();
    for prefix in ["export ", "default ", "async "] {
        text = text.strip_prefix(prefix).map_or(text, str::trim_start);
    }
    let Some(rest) = text.strip_prefix("function") else {
        return one_line_method_body(line_text).unwrap_or(line_text);
    };
    // `functionality(a) { ... }` and `functionHandler = ...` are not a
    // `function` declaration: the keyword ends at whitespace or `*`.
    if !rest.starts_with(|ch: char| ch.is_whitespace() || ch == '*') {
        return one_line_method_body(line_text).unwrap_or(line_text);
    }
    let Some(open) = rest.find('(') else {
        return line_text;
    };
    let mut depth = 0usize;
    let mut close = None;
    for (idx, ch) in rest.char_indices().skip_while(|(idx, _)| *idx < open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(after_params) = close.and_then(|idx| rest.get(idx + 1..)) else {
        return line_text;
    };
    let Some(brace) = after_params.find('{') else {
        return line_text;
    };
    // A body that continues on later lines has nothing after the brace to read.
    match after_params.get(brace + 1..).map(str::trim) {
        Some(body) if !body.is_empty() => body,
        _ => line_text,
    }
}

/// `text` up to the comments it ends with.
fn without_trailing_comment(text: &str) -> &str {
    let masked = super::classifier::ts_mask_keeping_byte_offsets(text);
    match text.split_at_checked(masked.trim_end().len()) {
        Some((code, rest)) if rest.trim_start().starts_with("//") => code,
        Some((code, rest)) if rest.trim_start().starts_with("/*") => code,
        _ => text,
    }
}

/// The expression of a function whose whole body is `return <expression>;` on
/// the line that declares it, with the text before the body (#22299):
/// `function ok(a, b) { return a + 1 <= b; }` or `const ok = (a, b) => {
/// return a + 1 <= b; };`. `None` for an `async` function, a generator and
/// any other body.
pub(crate) fn one_line_sole_return(line_text: &str) -> Option<(&str, &str)> {
    let line = without_trailing_comment(line_text.trim());
    let body = one_line_function_body(line);
    let body = if body.len() < line.len() {
        body
    } else {
        let masked = super::classifier::ts_mask_keeping_byte_offsets(line);
        let (head, _) = masked.split_once("=>")?;
        let after = line.get(head.len() + 2..)?;
        if masked.get(head.len() + 2..)?.contains("=>") {
            return None;
        }
        after.trim_start().strip_prefix('{')?.trim_start()
    };
    let head = line.get(..line.len() - body.len())?;
    let plain = !head.contains('*')
        && !head
            .split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
            .any(|word| word == "async");
    let statements = body.trim_end_matches(';').trim_end().strip_suffix('}')?;
    let statements = without_trailing_comment(statements.trim());
    let expression = statements.strip_prefix("return ")?.trim();
    let expression = expression.strip_suffix(';').unwrap_or(expression).trim();
    let masked = super::classifier::ts_mask_keeping_byte_offsets(expression);
    (plain && !expression.is_empty() && !masked.contains([';', '{', '}']))
        .then_some((head, expression))
}

/// The body of a method written on one line (`ok(a: number) { return a > 1; }`,
/// also with a trailing comma in an object literal), with its closing brace,
/// as [`one_line_function_body`] gives a function's (#21726).
///
/// Only a body that is one `return` of a `<`, `<=`, `>` or `>=` comparison of
/// two simple operands is read. Every other body keeps its parsed shape: a
/// guard or conditional read apart from what follows it would credit an exact
/// result that both versions give (`if (a >= 3) { return 3 } return a`).
fn one_line_method_body(line_text: &str) -> Option<&str> {
    let text = line_text.trim();
    let text = text
        .strip_suffix(',')
        .or_else(|| text.strip_suffix(';'))
        .map_or(text, str::trim_end);
    let text = strip_leading_decorators(text);
    // `return total(a) { ...` and `if (a) { ... }` are not method heads: every
    // word before the name is a modifier, and the name is not a keyword.
    let open = text.find(['(', '<'])?;
    let mut words = text.get(..open)?.split_whitespace().rev();
    let name = words
        .next()?
        .trim_start_matches('*')
        .trim_start_matches('#');
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
        || matches!(
            name,
            "if" | "for" | "while" | "switch" | "catch" | "with" | "function" | "super" | "return"
        )
        || !words.all(|word| {
            word.starts_with('@')
                || matches!(
                    word,
                    "public"
                        | "private"
                        | "protected"
                        | "static"
                        | "override"
                        | "readonly"
                        | "async"
                        | "get"
                        | "set"
                        | "*"
                )
        })
    {
        return None;
    }
    let mut params = text.get(open..)?;
    if params.starts_with('<') {
        let end = closing_angle_bracket(params)?;
        params = params.get(end + 1..)?.trim_start();
    }
    if !params.starts_with('(') {
        return None;
    }
    let after = params.get(closing_delimiter(params, '(', ')')? + 1..)?;
    let block = method_body_after_params(after)?;
    let close = closing_delimiter(block, '{', '}')?;
    if !one_line_method_suffix_allowed(block.get(close + 1..)?) {
        return None;
    }
    let inner = block.get(1..close)?.trim();
    return_relational_comparison(inner).and_then(|_| block.get(1..close))
}

/// Syntax-first probe-family classifier for a changed line of TypeScript
/// or JavaScript source.
///
/// Inspects the leading non-whitespace tokens of `line_text` and falls
/// back to substring shape checks for ternary / arrow-bodied expressions.
/// Matches the families documented in RIPR-SPEC-0027 and pinned by the
/// TypeScript probe-fixture family.
///
/// The adapter operates without a type checker, so ambiguous shapes keep
/// the historical `Predicate` / `Control` fallback but are marked
/// non-specific so later repair guidance does not invent discriminators.
pub(crate) fn classify_probe_shape_detail(line_text: &str) -> TypeScriptProbeShape {
    // A one-line function is read by its first statement without the
    // function's closing brace: `return a >= 1; }` is the returned comparison
    // `return a >= 1;`, as it would be on its own line (#17361).
    let trimmed = one_line_function_first_statement(line_text).trim_start();
    // Strip a leading `} ` (e.g., `} else if (...)`, `} else {`) so the
    // dedicated-keyword check still fires on close-brace-continuation
    // shapes that are common in JavaScript-style if/else ladders.
    let leading = trimmed.strip_prefix("} ").unwrap_or(trimmed).trim_start();

    if leading.starts_with("throw ")
        || leading.starts_with("throw(")
        || leading.starts_with("return Promise.reject(")
        || leading.starts_with("return Promise.reject ")
        || leading.starts_with("return await Promise.reject(")
        || leading.starts_with("return await Promise.reject ")
        || leading.starts_with("await Promise.reject(")
        || leading.starts_with("await Promise.reject ")
        || leading.starts_with("} catch ")
        || leading.starts_with("catch ")
    {
        return TypeScriptProbeShape::new(ProbeFamily::ErrorPath, DeltaKind::Control);
    }
    if is_object_literal_return_line(leading) {
        return TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value);
    }
    // `return cond ? a : b` and `return a > b` are predicate boundaries
    // first: a changed condition is witnessed only at its boundary input, so
    // crediting any exact return-value oracle would read a `>=` -> `>` change
    // as exposed. Python classifies both shapes the same way.
    if return_predicate_condition(leading).is_some() {
        return TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control);
    }
    if leading.starts_with("return ")
        || leading == "return;"
        || leading.starts_with("return;")
        || declared_arrow_value_body(leading)
    {
        return TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value);
    }
    if is_module_scalar_constant(line_text) {
        return TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value);
    }
    if leading.starts_with("if (")
        || leading.starts_with("if(")
        || leading.starts_with("else if (")
        || leading.starts_with("else if(")
        || leading.starts_with("while (")
        || leading.starts_with("while(")
        || leading.starts_with("for (")
        || leading.starts_with("for(")
        || leading.starts_with("switch (")
        || leading.starts_with("switch(")
        || leading.starts_with("case ")
        || leading.starts_with("default:")
        || is_yield_comparison_predicate(leading)
    {
        return TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control);
    }
    // Top-level ternary or short-circuit expression that is *not* embedded
    // in a `return` or assignment — treat as a predicate boundary.
    if (leading.contains("? ") && leading.contains(" : "))
        && !leading.starts_with("const ")
        && !leading.starts_with("let ")
        && !leading.starts_with("var ")
    {
        return TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control);
    }
    // A line that opens with a logical operator continues a condition
    // (`|| Array.isArray(value)`): no statement starts that way, so a call
    // in it is an operand of the condition, not a side-effect statement
    // (#18982).
    if ["||", "&&", "??"]
        .iter()
        .any(|operator| leading.starts_with(operator) && !leading[2..].starts_with('='))
    {
        return TypeScriptProbeShape::new(ProbeFamily::Predicate, DeltaKind::Control);
    }
    if is_object_literal_field_line(leading) {
        return TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value);
    }
    // Field / property assignments: `this.x = ...`, `obj.x = ...`, or
    // top-level binding declarations inside a constructor / setter body.
    // Detected only when the line has the form `<ident chain> = <expr>`
    // without a leading function-call shape; this keeps statement-level
    // call expressions in the SideEffect bucket below.
    if let Some(eq_idx) = leading.find(" = ")
        && !leading.starts_with("if ")
        && !leading.starts_with("else ")
        && !leading.starts_with("return")
        && !leading.starts_with("throw")
    {
        let lhs = &leading[..eq_idx];
        let looks_like_assignment = lhs.chars().all(|c| {
            crate::analysis::is_name_letter(c) || c == '_' || c == '.' || c == '[' || c == ']'
        });
        let looks_like_declaration =
            lhs.starts_with("const ") || lhs.starts_with("let ") || lhs.starts_with("var ");
        if looks_like_assignment && !looks_like_declaration {
            // `module.exports = function pad(s, w, ch = ' ') {` and
            // `exports.range = (a, b) => {` define a function; they write no
            // field a test observes. Read the assigned function as its own
            // declaration would be, so a changed default parameter or
            // signature keeps the conservative fallback instead of crediting
            // an exact-value oracle as a field write (#17743).
            let mut assigned = leading[eq_idx + 3..].trim();
            while let Some((target, value)) = assigned.split_once('=')
                && !value.starts_with(['=', '>'])
                && is_safe_javascript_member_path(target)
            {
                assigned = value.trim_start();
            }
            if assigned_function_header(assigned) {
                // An Allman function signature ends in `)` and would
                // otherwise be read as a call statement.
                if assigned.ends_with(')') {
                    return TypeScriptProbeShape::ambiguous_fallback();
                }
                return classify_probe_shape_detail(assigned);
            }
            return TypeScriptProbeShape::new(ProbeFamily::FieldConstruction, DeltaKind::Value);
        }
    }
    // Bare call-expression statement (e.g., `tracker.record(event);`,
    // `await logger.flush();`). Detected by trailing `);` after stripping
    // optional `await ` / `void ` / trailing comments.
    let call_candidate = leading
        .strip_prefix("await ")
        .unwrap_or(leading)
        .strip_prefix("void ")
        .unwrap_or_else(|| leading.strip_prefix("await ").unwrap_or(leading))
        .trim_end();
    let call_candidate = call_candidate
        .strip_suffix(';')
        .unwrap_or(call_candidate)
        .trim_end();
    if call_candidate.ends_with(')')
        && call_candidate.contains('(')
        && !call_candidate.starts_with("if")
        && !call_candidate.starts_with("while")
        && !call_candidate.starts_with("for")
        && !call_candidate.starts_with("switch")
        && !call_candidate.starts_with("return")
        && !call_candidate.starts_with("throw")
        && !call_candidate.starts_with("const ")
        && !call_candidate.starts_with("let ")
        && !call_candidate.starts_with("var ")
    {
        return TypeScriptProbeShape::new(ProbeFamily::SideEffect, DeltaKind::Effect);
    }
    // Fall through conservatively. The adapter does not recognise this shape,
    // so flagging it as a generic predicate-control change avoids committing
    // to a more specific family the preview surface cannot confirm.
    TypeScriptProbeShape::ambiguous_fallback()
}

/// Whether the right side of an assignment opens a function value: a
/// `function` expression (optionally `async`, a generator, named or not) or
/// an arrow ending at `=>` or `=> {`. The parameters must start the assigned
/// value, so `register(x => {` still reads as an assignment of a call result.
fn assigned_function_header(assigned: &str) -> bool {
    let value = assigned
        .strip_prefix("async ")
        .map_or(assigned, str::trim_start);
    if let Some(rest) = value.strip_prefix("function")
        && rest.starts_with(|ch: char| ch.is_whitespace() || ch == '*' || ch == '(')
    {
        return true;
    }
    let head = assigned.strip_suffix('{').unwrap_or(assigned).trim_end();
    if !head.ends_with("=>") {
        return false;
    }
    // Complete just the block for the line-text fallback. Parsing the whole
    // right side distinguishes a curried arrow from a callback return type,
    // and handles delimiters inside regexes, comments and generic arguments.
    let expression = format!("{head} {{}}");
    // The fragment has no source path. Use the JSX nesting budget as a
    // default value can itself be JSX, then try the two dialects.
    parse_on_worker(Path::new("header.tsx"), &expression, |_, text, allocator| {
        let parsed = Parser::new(allocator, text, SourceType::ts())
            .parse_expression()
            .or_else(|_| Parser::new(allocator, text, SourceType::tsx()).parse_expression());
        matches!(
            parsed,
            Ok(Expression::ArrowFunctionExpression(arrow))
                if !arrow.expression && arrow.span.start == 0 && arrow.span.end as usize == text.len()
        )
    })
    // A worker refusal cannot justify field credit for a possible header.
    .unwrap_or(true)
}

/// The shape a finding presents (#14381). Analysis keeps the conservative
/// ambiguous fallback, `(Predicate, Control)` with `specific: false`, for a
/// changed line it does not recognise, because its gates, oracle admission and
/// credit are calibrated on it. Only what the finding says about itself (probe
/// family and delta) reads as a value, and only for a plain single-name
/// `const`/`let`/`var` declaration whose right side carries no condition, so a
/// declaration such as `const desc = Object.getOwnPropertyDescriptor(raw, key);`
/// is no longer described as "a condition or comparison changed". A
/// recognised (specific) shape is returned unchanged.
pub(crate) fn presented_typescript_shape(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
) -> (ProbeFamily, DeltaKind) {
    if !probe_shape.specific
        && matches!(probe_shape.family, ProbeFamily::Predicate)
        && matches!(probe_shape.delta, DeltaKind::Control)
        && is_typescript_plain_value_declaration(line_text)
    {
        (ProbeFamily::ReturnValue, DeltaKind::Value)
    } else {
        (probe_shape.family.clone(), probe_shape.delta.clone())
    }
}

/// A single-name `const`/`let`/`var` declaration whose initializer is a plain
/// value expression (#14381): `const desc = Object.getOwnPropertyDescriptor(raw,
/// key);`, `let total: number = base - bonus;`. The recognizer is closed: the
/// target is one identifier with at most a simple type annotation, the whole
/// statement ends on the line with `;`, and any initializer that could carry a
/// comparison, boolean or nullish operator, conditional, negation, membership
/// or type test, arrow function, `await` or `yield` keeps the conservative
/// predicate default. Quoted text is ignored when looking for those markers.
pub(crate) fn is_typescript_plain_value_declaration(line_text: &str) -> bool {
    let trimmed = line_text.trim();
    // `export const x = ...;` declares the same plain value (#14391 review).
    let trimmed = trimmed
        .strip_prefix("export ")
        .map_or(trimmed, str::trim_start);
    let Some(rest) = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| trimmed.strip_prefix(keyword))
    else {
        return false;
    };
    let Some((target, initializer)) = rest.split_once('=') else {
        return false;
    };
    let target = match target.split_once(':') {
        Some((name, annotation)) => {
            let annotation = annotation.trim();
            let clean = !annotation.is_empty()
                && annotation.chars().all(|ch| {
                    crate::analysis::is_name_letter(ch)
                        || matches!(
                            ch,
                            '_' | '$' | '.' | '[' | ']' | '<' | '>' | ',' | '|' | ' '
                        )
                });
            if !clean {
                return false;
            }
            name.trim()
        }
        None => target.trim(),
    };
    let is_identifier = target
        .chars()
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
        && target
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$');
    if !is_identifier {
        return false;
    }
    // The statement must end on this line with `;`. Without it the
    // initializer may continue (`const message = isError` followed by
    // `? "x" : "y";`, or a leading `&&`/`||`/`??` continuation), so the
    // changed condition could sit on a later line. A trailing comment or a
    // further `;` joins more text and is refused too.
    let Some(initializer) = initializer.trim().strip_suffix(';') else {
        return false;
    };
    let initializer = initializer.trim_end();
    if initializer.is_empty()
        || initializer.ends_with(',')
        || bracket_depth_outside_quotes(initializer) != Some(0)
    {
        return false;
    }
    // A template interpolation runs code the quote blanking would hide
    // (`${ready ? 'yes' : 'no'}`), so any `${` keeps the fallback.
    if initializer.contains("${") {
        return false;
    }
    // Brackets are spaced out and any whitespace run (tabs included) reads
    // as one space, so the word-bounded markers below see `key\tin\tobj`,
    // `key in(obj)` and `typeof(value)` as their spaced forms.
    let code = without_quoted_text(initializer)
        .replace("?.", ".")
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('[', " [ ")
        .replace(']', " ] ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let padded = format!(" {code} ");
    ![
        "<",
        ">",
        "=",
        "!",
        "?",
        "&&",
        "||",
        ";",
        "//",
        "/*",
        " in ",
        " instanceof ",
        "typeof ",
        "await ",
        "yield",
        "function",
    ]
    .iter()
    .any(|marker| padded.contains(marker))
}

/// Net bracket depth of `text` outside quoted strings, or `None` when a closer
/// appears before its opener or a string never closes.
fn bracket_depth_outside_quotes(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(opener) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == opener {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    quote.is_none().then_some(depth)
}

/// `text` with the contents of `"…"`, `'…'` and `` `…` `` literals blanked, so
/// an operator inside a string is not read as code.
fn without_quoted_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(opener) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == opener {
                quote = None;
                out.push(ch);
                continue;
            }
            out.push(' ');
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        }
        out.push(ch);
    }
    out
}

/// `line_text` from its first code on: the block comments it opens with, and
/// the end of one opened above it, are left out (#22886). Empty when a comment
/// runs past the line. U+FEFF is whitespace in JavaScript.
pub(crate) fn code_after_leading_comments(line_text: &str) -> &str {
    fn trimmed(text: &str) -> &str {
        text.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
    }
    let text = trimmed(line_text.trim_end());
    let mut code = trimmed(text.strip_prefix("*/").unwrap_or(text));
    while let Some(comment) = code.strip_prefix("/*") {
        code = comment
            .split_once("*/")
            .map_or("", |(_, rest)| trimmed(rest));
    }
    code
}

/// Returns `true` for an added TypeScript/JavaScript line that carries no
/// behavior of its own: blank, comment-only, or punctuation-only (`}`, `});`,
/// `)`, `],`). Mirrors the Rust `should_ignore_changed_line` filter; such a
/// line would otherwise become an ambiguous-fallback probe.
pub(crate) fn should_ignore_typescript_changed_line(line_text: &str) -> bool {
    let text = code_after_leading_comments(line_text);
    text.is_empty()
        || text.starts_with("//")
        || text.chars().all(|ch| {
            matches!(ch, '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',') || ch.is_whitespace()
        })
}

/// A line that changes only block punctuation (`{`, `}`, `});`, …). Such a
/// line is excluded from replacement counts but can still alter control flow
/// (#22006 / throw-class repair admission). JSDoc/block comments can contain
/// `{` / `}` without moving control flow, so ignore comment-only lines here.
pub(crate) fn is_brace_structure_changed_line(line_text: &str) -> bool {
    let text = line_text.trim();
    !text.is_empty()
        && !text.starts_with("//")
        && !text.starts_with("/*")
        && !text.starts_with("*/")
        && text.chars().all(|ch| {
            matches!(ch, '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',') || ch.is_whitespace()
        })
        && text.chars().any(|c| matches!(c, '{' | '}'))
}

#[cfg(test)]
pub(crate) fn classify_probe_shape(line_text: &str) -> (ProbeFamily, DeltaKind) {
    let detail = classify_probe_shape_detail(line_text);
    (detail.family, detail.delta)
}

pub(crate) fn is_object_literal_return_line(line_text: &str) -> bool {
    let trimmed = line_text.trim_start();
    trimmed.starts_with("return {") || trimmed.starts_with("return ({")
}

fn is_object_literal_field_line(line_text: &str) -> bool {
    let trimmed = line_text.trim();
    if trimmed.starts_with("case ")
        || trimmed.starts_with("default:")
        || trimmed.starts_with("import ")
        || trimmed.starts_with("export ")
        || trimmed.ends_with(';')
        || trimmed.contains("=>")
    {
        return false;
    }
    let Some((key, rest)) = trimmed.split_once(':') else {
        return false;
    };
    let key = key.trim().trim_matches('"').trim_matches('\'');
    !key.is_empty()
        && !rest
            .trim_end_matches(',')
            .trim_end_matches('}')
            .trim()
            .is_empty()
        && key
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

pub(crate) fn typescript_flow_sink_for(
    probe_shape: &TypeScriptProbeShape,
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
) -> Option<FlowSinkFact> {
    if !probe_shape.specific {
        return None;
    }
    let kind = match probe_shape.family {
        ProbeFamily::ReturnValue => FlowSinkKind::ReturnValue,
        ProbeFamily::ErrorPath => FlowSinkKind::ErrorVariant,
        ProbeFamily::FieldConstruction => {
            if is_computed_field_construction(line_text) {
                return None;
            }
            FlowSinkKind::StructField
        }
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            if is_computed_member_call(line_text) {
                return None;
            }
            FlowSinkKind::CallEffect
        }
        ProbeFamily::Predicate | ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => {
            return None;
        }
    };

    Some(FlowSinkFact {
        kind,
        text: line_text.trim().to_string(),
        line,
        owner: Some(owner.symbol_id()),
    })
}

pub(crate) fn typescript_missing_discriminators(
    probe_shape: &TypeScriptProbeShape,
    line: usize,
    line_text: &str,
    flow_sink: Option<&FlowSinkFact>,
) -> Vec<MissingDiscriminatorFact> {
    if !probe_shape.specific {
        return Vec::new();
    }
    let Some(value) = typescript_missing_discriminator_value(&probe_shape.family, line_text) else {
        return Vec::new();
    };

    vec![MissingDiscriminatorFact::equality_spelled(
        value,
        typescript_missing_discriminator_reason(&probe_shape.family, line),
        flow_sink.cloned(),
    )]
}

pub(crate) fn typescript_missing_discriminator_reason(
    probe_family: &ProbeFamily,
    line: usize,
) -> String {
    let shape = match probe_family {
        ProbeFamily::Predicate => "equality-boundary",
        ProbeFamily::ReturnValue => "returned-value",
        ProbeFamily::ErrorPath => "thrown or rejected error",
        ProbeFamily::FieldConstruction => "field/object value",
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => "call side effect",
        ProbeFamily::MatchArm => "match-arm",
        ProbeFamily::StaticUnknown => "static",
    };
    format!("changed TypeScript {shape} at line {line} lacks a concrete preview discriminator")
}

pub(crate) fn typescript_missing_discriminator_value(
    probe_family: &ProbeFamily,
    line_text: &str,
) -> Option<String> {
    match probe_family {
        ProbeFamily::Predicate => typescript_boundary_discriminator(line_text),
        ProbeFamily::ReturnValue => typescript_return_value_discriminator(line_text),
        ProbeFamily::ErrorPath => typescript_error_path_discriminator(line_text),
        ProbeFamily::FieldConstruction => typescript_field_value_discriminator(line_text),
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            typescript_call_effect_discriminator(line_text)
        }
        ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => None,
    }
}

pub(crate) fn typescript_boundary_discriminator(line_text: &str) -> Option<String> {
    typescript_boundary_discriminator_with_shape(line_text).map(|(boundary, _)| boundary)
}

/// Like [`typescript_boundary_discriminator`], and reports whether the
/// boundary came from a nullish-coalescing expression (`a ?? b`). A nullish
/// boundary is the literal operand that changes the outcome when the left
/// side is nullish (#4104-E2), so the caller may additionally accept the
/// nullish boundary input at the left operand's read position.
pub(crate) fn typescript_boundary_discriminator_with_shape(
    line_text: &str,
) -> Option<(String, bool)> {
    match typescript_boundary_comparison_parts(line_text)? {
        TsBoundaryComparison::Kind(kind_test) => kind_test.map(|boundary| (boundary, false)),
        TsBoundaryComparison::Operands {
            left,
            right,
            nullish,
            ..
        } => Some((format!("{left} == {right}"), nullish)),
    }
}

/// The changed comparison read by [`typescript_boundary_discriminator_with_shape`]:
/// a `typeof` kind test, or its two simple operands with the operator between
/// them.
pub(crate) enum TsBoundaryComparison {
    Kind(Option<String>),
    Operands {
        left: String,
        operator: &'static str,
        right: String,
        nullish: bool,
    },
}

/// The comparison a changed predicate line names, with its operator (#18978).
pub(crate) fn typescript_boundary_comparison_parts(
    line_text: &str,
) -> Option<TsBoundaryComparison> {
    // Only the condition of `return cond ? a : b` is the boundary; a
    // comparison inside an arm is not what selects the branch.
    let line_text = one_line_function_first_statement(line_text);
    let expression = return_predicate_condition(line_text.trim())
        .map(str::to_string)
        .unwrap_or_else(|| strip_typescript_control_prefix(line_text));
    // The nullish flag comes from the quote-aware normalization, not a raw
    // `contains("??")`: a `??` inside a string literal (`total >= 100 &&
    // "??"`) is not a nullish coalesce, and arming the nullish-input witness
    // path for it would credit a `null` argument through a boundary that
    // never reads a nullish side (#4213 thread PRRT_kwDOSiSx0c6mUnSc).
    let (expression, nullish) = normalize_ts_comparison_operands(&expression);
    // Read the comparison in code spans only: an operator inside a string
    // literal (`kind === "a>=b"`) is never the boundary (#11256). Which
    // comparison of a compound condition changed is chosen from the old and
    // new line by `typescript_changed_boundary_text` (#10399), not here.
    let operators = comparison_operators_in_code(&expression);
    let (idx, operator) = COMPARISON_OPERATORS.iter().find_map(|operator| {
        operators
            .iter()
            .find(|(_, found)| found == operator)
            .map(|(idx, _)| (*idx, *operator))
    })?;
    let left_raw = expression.get(..idx)?.trim();
    let right_raw = expression.get(idx + operator.len()..)?.trim();
    if operand_looks_like_call(left_raw) || operand_looks_like_call(right_raw) {
        return None;
    }
    // `typeof input === "function"` tests the KIND of `input`, so
    // `input == "function"` would name a value the guard never
    // compares (#11196). Name the kind test or name nothing.
    if let Some(kind_test) = typeof_kind_test(&expression, idx, operator) {
        return Some(TsBoundaryComparison::Kind(kind_test));
    }
    let left = comparison_operand_before(&expression, idx)?;
    let right = comparison_operand_after(&expression, idx + operator.len())?;
    if is_simple_typescript_discriminator_operand(unsigned_operand(&left))
        && is_simple_typescript_discriminator_operand(unsigned_operand(&right))
    {
        return Some(TsBoundaryComparison::Operands {
            left,
            operator,
            right,
            nullish,
        });
    }
    None
}

/// The `typeof <operand> == "<kind>"` discriminator of an equality test on
/// a `typeof` expression. `None` when the comparison does not involve
/// `typeof`; `Some(None)` when it does but names no checkable kind (two
/// `typeof` sides, a relational operator, or a non-literal kind), so the
/// caller withholds the discriminator rather than naming the type-name
/// string as if it were the input.
fn typeof_kind_test(expression: &str, idx: usize, operator: &str) -> Option<Option<String>> {
    let left_raw = expression.get(..idx)?.trim_end();
    let right_raw = expression.get(idx + operator.len()..)?.trim_start();
    let left_operand = left_raw
        .rsplit_once(char::is_whitespace)
        .and_then(|(head, operand)| head.trim_end().ends_with("typeof").then_some(operand));
    let right_operand = right_raw
        .strip_prefix("typeof ")
        .map(|rest| {
            let end = rest
                .find(|ch: char| {
                    !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '.'))
                })
                .unwrap_or(rest.len());
            rest.get(..end).unwrap_or("")
        })
        .filter(|operand| !operand.is_empty());
    if left_operand.is_none() && right_operand.is_none() {
        return None;
    }
    if left_operand.is_some() && right_operand.is_some() {
        return Some(None);
    }
    if !matches!(operator, "===" | "!==" | "==" | "!=") {
        return Some(None);
    }
    let (operand, kind) = match (left_operand, right_operand) {
        (Some(operand), None) => (
            operand,
            comparison_operand_after(expression, idx + operator.len()),
        ),
        (None, Some(operand)) => (operand, comparison_operand_before(expression, idx)),
        _ => return Some(None),
    };
    let Some(kind) = kind else {
        return Some(None);
    };
    let quote = kind.chars().next().filter(|ch| matches!(ch, '"' | '\''));
    let body = quote.and_then(|quote| {
        kind.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
    });
    let (Some(body), true) = (
        body.filter(|body| !body.is_empty() && body.chars().all(|ch| ch.is_ascii_alphabetic())),
        is_simple_typescript_discriminator_operand(operand) && !operand.contains(['"', '\'']),
    ) else {
        return Some(None);
    };
    Some(Some(format!("typeof {operand} == \"{body}\"")))
}

/// The boundary condition of a returned predicate: the condition of a
/// returned ternary, or a returned relational comparison of two simple
/// operands (`return total > 100;`).
fn return_predicate_condition(leading: &str) -> Option<&str> {
    return_ternary_condition(leading).or_else(|| return_relational_comparison(leading))
}

/// The expression of `return <a> <op> <b>;` when it is exactly one
/// relational comparison (`<`, `<=`, `>`, `>=`) and each side is a whole
/// simple operand. Equality stays a return value: an equality flip inverts
/// the result for every input, so any exact oracle can observe it.
fn return_relational_comparison(leading: &str) -> Option<&str> {
    let expression = leading
        .strip_prefix("return ")?
        .trim()
        .trim_end_matches(';')
        .trim();
    let expression = return_grouping::ungrouped_return_expression(expression);
    let (start, operator) = ["<=", ">=", "<", ">"]
        .into_iter()
        .find_map(|operator| expression.find(operator).map(|idx| (idx, operator)))?;
    let left = comparison_operand_before(expression, start)?;
    let right = comparison_operand_after(expression, start + operator.len())?;
    if !is_simple_typescript_discriminator_operand(unsigned_operand(&left))
        || !is_simple_typescript_discriminator_operand(unsigned_operand(&right))
    {
        return None;
    }
    sole_relational_comparison(expression, start, start + operator.len(), &left, &right)
        .then_some(expression)
}

/// `expression` is only `left`, the relational operator at `operator_start`, and `right`.
/// Spacing around the operator may be omitted (`a<=b`).
fn sole_relational_comparison(
    expression: &str,
    operator_start: usize,
    operator_end: usize,
    left: &str,
    right: &str,
) -> bool {
    let Some(left_raw) = expression.get(..operator_start).map(str::trim_end) else {
        return false;
    };
    left_raw == left
        && relational_comparison_suffix_is_operand_only(expression, operator_end, right)
}

fn relational_comparison_suffix_is_operand_only(
    expression: &str,
    operator_end: usize,
    right: &str,
) -> bool {
    let mut slice = expression.get(operator_end..).unwrap_or_default();
    slice = slice.trim_start();
    let unsigned = unsigned_operand(right);
    if let Some(unsigned_right) = right.strip_prefix('-') {
        if slice.starts_with('-') {
            slice = slice.get(1..).unwrap_or_default().trim_start();
        }
        slice = match slice.strip_prefix(unsigned_right) {
            Some(rest) => rest,
            None => return false,
        };
    } else if let Some(rest) = slice.strip_prefix(right) {
        slice = rest;
    } else if let Some(rest) = slice.strip_prefix(unsigned) {
        slice = rest;
    } else {
        return false;
    }
    slice.trim().trim_end_matches(';').trim().is_empty()
}

/// The condition of a returned conditional: `return <condition> ? <a> : <b>`,
/// `return (<condition> ? <a> : <b>)`, or the same expression as the body of
/// a declared concise arrow (`const f = (n) => <condition> ? <a> : <b>`).
/// ` ? ` and ` : ` must sit outside strings and comments; `??` and `?.` never
/// match ` ? `.
fn return_ternary_condition(leading: &str) -> Option<&str> {
    let expression = returned_expression(leading)?;
    // A returned or declared arrow's own body is not the conditional.
    let question = expression.match_indices(" ? ").find_map(|(idx, _)| {
        (!line_prefix_looks_like_comment_or_string(expression, idx)
            && !inside_block_comment(expression, idx))
        .then_some(idx)
    })?;
    if !contains_unquoted_shape(expression.get(question + 3..)?, " : ") {
        return None;
    }
    if expression.get(..question)?.contains(" => ") {
        return None;
    }
    let condition = expression.get(..question)?.trim();
    // `(cond ? a : b)`: the opening paren wraps the whole conditional, so it
    // is unmatched inside the condition. A balanced `(a > b) ? x : y` keeps
    // its parens.
    let condition = wrapper_paren_inner(condition).unwrap_or(condition);
    (!condition.is_empty()).then_some(condition)
}

/// `(cond ? a : b)`: the inner text when the leading paren wraps the whole
/// condition and never closes inside it. `(a > b) && (c)` keeps its parens,
/// and a quote may hold a paren, so quoted text is not trusted.
fn wrapper_paren_inner(condition: &str) -> Option<&str> {
    let inner = condition.strip_prefix('(')?;
    if inner.contains(['"', '\'', '`']) {
        return None;
    }
    let mut depth = 0usize;
    for ch in inner.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0).then(|| inner.trim())
}

/// `(a, b)` or `(a, b): Type`: the first paren group closes, then nothing or
/// a return annotation follows, so ` => ` belongs to this parameter list.
fn parameters_close_before_annotation(parameters: &str) -> bool {
    let mut depth = 0usize;
    for (idx, ch) in parameters.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = match depth.checked_sub(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if depth == 0 {
                    let rest = parameters.get(idx + 1..).unwrap_or("").trim_start();
                    return rest.is_empty() || rest.starts_with(':');
                }
            }
            _ => {}
        }
    }
    false
}

/// The expression a line returns: after `return `, or after the `=>` of a
/// declared concise arrow (`export const f = (n) => <expr>`). A callback
/// arrow nested in a call (`xs.map((x) => x > 1 ? a : b)`) is not a declared
/// body, and a block body (`=> {`) returns nothing here.
pub(super) fn returned_expression(leading: &str) -> Option<&str> {
    if let Some(expression) = leading.strip_prefix("return ") {
        return Some(expression.trim_start());
    }
    // `[export ](const|let|var) name[: Type] = <initializer>`: the first ` = `
    // must close a plain declaration head, not a destructuring or parameter
    // default (`const { f = (x) => ... } = o`, `function g(cb = x => ...)`).
    let declaration = leading.strip_prefix("export ").unwrap_or(leading);
    let declaration = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| declaration.strip_prefix(keyword))?;
    let (head, initializer) = declaration.split_once(" = ")?;
    if head.contains(['(', '{', '[', ',']) {
        return None;
    }
    let initializer = initializer.trim_start();
    let initializer = initializer.strip_prefix("async ").unwrap_or(initializer);
    // The arrow is the declaration's own initializer: `(params)[: Type]` or
    // one bare parameter, with nothing (a call, a ternary) in front of it.
    let (parameters, body) = initializer.split_once(" => ")?;
    let own_arrow = if parameters.starts_with('(') {
        !parameters.contains(['"', '\'', '`'])
            && !parameters.contains(" ? ")
            && parameters_close_before_annotation(parameters)
    } else {
        !parameters.is_empty()
            && parameters
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
    };
    if !own_arrow {
        return None;
    }
    // A block body returns nothing here, and a curried arrow's body is
    // another function, not the conditional.
    let body = body.trim_start();
    let curried = match body.split_once(" ? ") {
        Some((before, _)) => before.contains(" => "),
        // A body that merely calls with a callback (`xs.reduce((a, b) => a + b, 0)`)
        // is a value; only a body that is itself an arrow head is a function.
        None => starts_with_arrow_head(body),
    };
    (!body.starts_with('{') && !curried).then_some(body)
}

/// A declared concise arrow (`export const f = (n) => n * 2;`) returns its
/// body, so the changed body is the returned value. A body with a comparison
/// operator or a type argument (`<`, `>`, outside the `=>` of a callback) may
/// be a predicate whose boundary an exact value does not witness, so it keeps
/// the unrecognised-shape fallback.
pub(crate) fn declared_arrow_value_body(leading: &str) -> bool {
    returned_expression(leading).is_some_and(|body| {
        let masked = ts_mask_literals_and_comments(body);
        !masked.replace("=>", "").contains(['<', '>'])
    })
}

/// `true` for a module-level scalar constant declaration at column zero,
/// `[export ]const NAME[: Type] = <literal>;`, whose initializer is one
/// string, number, boolean or `null` literal. A test that reads the constant
/// observes its value the way a call observes a returned value, so the edit
/// is a value change rather than an unrecognised line. A nested declaration
/// (indented), a computed initializer, a template with a substitution or a
/// destructuring head keeps the unrecognised-shape fallback.
pub(crate) fn is_module_scalar_constant(line_text: &str) -> bool {
    module_scalar_constant_literal(line_text).is_some()
}

/// The literal a column-zero module scalar constant declaration assigns.
pub(crate) fn module_scalar_constant_literal(line_text: &str) -> Option<&str> {
    let line = line_text.trim_end();
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let declaration = line.strip_prefix("export ").unwrap_or(line);
    let declaration = declaration.strip_prefix("const ")?;
    let (head, initializer) = declaration.split_once(" = ")?;
    let name = head
        .split_once(':')
        .map_or(head, |(name, _)| name)
        .trim_end();
    if name.is_empty()
        || name.starts_with(|c: char| c.is_ascii_digit())
        || !name
            .chars()
            .all(|c| c == '_' || c == '$' || crate::analysis::is_name_letter(c))
        || head.contains(['(', '{', '[', ',', '='])
    {
        return None;
    }
    let initializer = initializer.trim();
    let initializer = initializer
        .strip_suffix(';')
        .unwrap_or(initializer)
        .trim_end();
    is_scalar_literal(initializer).then_some(initializer)
}

/// A JavaScript numeric literal: decimal with optional fraction and exponent,
/// a `0x`/`0o`/`0b` integer, `_` separators between digits, optional `n`.
fn is_numeric_literal(text: &str) -> bool {
    fn digits(text: &str, radix: u32) -> bool {
        !text.is_empty()
            && !text.starts_with('_')
            && !text.ends_with('_')
            && !text.contains("__")
            && text.chars().all(|c| c == '_' || c.is_digit(radix))
    }
    let text = text.strip_suffix('n').unwrap_or(text);
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return digits(rest, radix);
        }
    }
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (text, None),
    };
    if let Some(exponent) = exponent
        && !digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent), 10)
    {
        return false;
    }
    match mantissa.split_once('.') {
        Some((whole, fraction)) => {
            digits(whole, 10) && (fraction.is_empty() || digits(fraction, 10))
        }
        None => digits(mantissa, 10),
    }
}

fn is_scalar_literal(text: &str) -> bool {
    if matches!(text, "true" | "false" | "null") {
        return true;
    }
    if is_numeric_literal(text.strip_prefix('-').unwrap_or(text)) {
        return true;
    }
    let mut chars = text.chars();
    let (Some(open), Some(close)) = (chars.next(), text.chars().next_back()) else {
        return false;
    };
    if text.len() < 2 || open != close || !matches!(open, '"' | '\'' | '`') {
        return false;
    }
    let inner = &text[open.len_utf8()..text.len() - close.len_utf8()];
    // One literal: the quote does not recur unescaped, and a template has no
    // substitution.
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == open {
            return false;
        }
    }
    !(escaped || open == '`' && inner.contains("${"))
}

/// The name a declared concise arrow line binds (`double` for
/// `export const double = (n) => n * 2;`), or `None` when the line is not a
/// declared arrow value. A nested local arrow binds another name than the
/// owner it sits in.
pub(crate) fn declared_arrow_value_name(line_text: &str) -> Option<&str> {
    let trimmed = line_text.trim_start();
    let leading = trimmed.strip_prefix("} ").unwrap_or(trimmed).trim_start();
    if leading.starts_with("return ") || !declared_arrow_value_body(leading) {
        return None;
    }
    let declaration = leading.strip_prefix("export ").unwrap_or(leading);
    let declaration = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| declaration.strip_prefix(keyword))?;
    let (head, _) = declaration.split_once(" = ")?;
    let name = head.split(':').next()?.trim();
    (!name.is_empty()).then_some(name)
}

/// `x => ...`, `(a, b) => ...` or `async (a): T => ...` at the start of `text`.
fn starts_with_arrow_head(text: &str) -> bool {
    let text = text.strip_prefix("async ").unwrap_or(text).trim_start();
    if text.starts_with('(') {
        let mut depth = 0usize;
        for (idx, ch) in text.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let rest = text.get(idx + 1..).unwrap_or("").trim_start();
                        return rest.starts_with("=>")
                            || (rest.starts_with(':') && rest.contains("=>"));
                    }
                }
                _ => {}
            }
        }
        return false;
    }
    let ident_len = text
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')))
        .unwrap_or(text.len());
    ident_len > 0
        && text
            .get(ident_len..)
            .is_some_and(|rest| rest.trim_start().starts_with("=>"))
}

pub(crate) fn typescript_return_value_discriminator(line_text: &str) -> Option<String> {
    let expression = line_text
        .trim()
        .strip_prefix("return")?
        .trim()
        .trim_end_matches(';')
        .trim();
    if expression.is_empty() || expression == "{" || expression == "({" {
        None
    } else {
        let expression = return_grouping::grouped_return_expression(expression);
        Some(format!("return value == {expression}"))
    }
}

fn typescript_error_path_discriminator(line_text: &str) -> Option<String> {
    let text = one_line_function_first_statement(line_text)
        .trim()
        .trim_end_matches(';')
        .trim();
    if super::throw_boundary_guard::line_is_guarded_throw(text) {
        let operand = super::throw_boundary_guard::guarded_throw_operand(text)?;
        return typescript_error_value("throws", &operand);
    }
    if text.starts_with("throw ") || text.starts_with("throw(") {
        let raised = text
            .strip_prefix("throw ")
            .or_else(|| text.strip_prefix("throw("))
            .unwrap_or(text)
            .trim()
            .trim_end_matches(')');
        return typescript_error_value("throws", raised);
    }
    if let Some(argument) = promise_reject_argument(text) {
        return typescript_error_value("rejects", argument);
    }
    if text.starts_with("catch ") || text.starts_with("} catch ") {
        return Some("catch branch executes".to_string());
    }
    None
}

fn promise_reject_argument(text: &str) -> Option<&str> {
    let marker = "Promise.reject(";
    let start = text.find(marker)? + marker.len();
    let tail = text.get(start..)?;
    let end = tail.rfind(')')?;
    Some(tail.get(..end)?.trim())
}

fn typescript_error_value(prefix: &str, expression: &str) -> Option<String> {
    let expression = expression.trim();
    let error_type = if let Some(constructed) = expression.strip_prefix("new ") {
        constructed
            .split_once('(')
            .map(|(ty, _)| ty.trim())
            .unwrap_or(constructed.trim())
    } else if let Some((callee, _)) = expression.split_once('(') {
        let callee = callee.trim();
        if !starts_with_uppercase(callee) && !callee.ends_with("Error") {
            return None;
        }
        callee
    } else {
        let message = first_typescript_string_literal(expression)?;
        return Some(format!("{prefix} error matching {message}"));
    };
    if error_type.is_empty() {
        return None;
    }
    if let Some(message) = first_typescript_string_literal(expression) {
        Some(format!("{prefix} {error_type} matching {message}"))
    } else {
        Some(format!("{prefix} {error_type}"))
    }
}

fn typescript_field_value_discriminator(line_text: &str) -> Option<String> {
    let text = line_text.trim().trim_end_matches(';').trim();
    if let Some(discriminator) = typescript_return_object_field_discriminator(text) {
        return Some(discriminator);
    }
    if let Some(discriminator) = typescript_object_field_discriminator(text) {
        return Some(discriminator);
    }
    let (lhs, rhs) = split_typescript_assignment(text)?;
    if lhs.is_empty() || rhs.is_empty() || lhs.contains('[') || lhs.contains(']') {
        None
    } else {
        Some(format!("{lhs} == {rhs}"))
    }
}

fn typescript_return_object_field_discriminator(line_text: &str) -> Option<String> {
    let expression = line_text
        .strip_prefix("return ")?
        .trim()
        .strip_prefix('(')
        .unwrap_or_else(|| {
            line_text
                .strip_prefix("return ")
                .unwrap_or(line_text)
                .trim()
        })
        .trim();
    let body = expression.strip_prefix('{')?;
    typescript_object_field_discriminator(body)
}

fn typescript_object_field_discriminator(line_text: &str) -> Option<String> {
    let body = line_text.trim().trim_end_matches(')').trim_end_matches('}');
    let (raw_key, rest) = body.split_once(':')?;
    let key = raw_key.trim().trim_matches('"').trim_matches('\'');
    let value = rest
        .split(',')
        .next()
        .unwrap_or(rest)
        .trim()
        .trim_end_matches('}')
        .trim();
    if !is_simple_typescript_object_key(key) || value.is_empty() {
        None
    } else {
        Some(format!("{key} == {value}"))
    }
}

fn typescript_call_effect_discriminator(line_text: &str) -> Option<String> {
    if is_computed_member_call(line_text) {
        return None;
    }
    let (callee, args) = typescript_call_parts(line_text)?;
    let first_arg = args
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches(')')
        .trim();
    if callee.to_ascii_lowercase().contains("mock") || callee.to_ascii_lowercase().contains("spy") {
        if first_arg.is_empty() {
            Some(format!("mock interaction {callee} is called"))
        } else {
            Some(format!("mock interaction {callee} called with {first_arg}"))
        }
    } else if let Some(literal) = first_typescript_string_literal(line_text) {
        if callee.contains("log") || callee.starts_with("console.") {
            Some(format!("log contains {literal}"))
        } else {
            Some(format!("call {callee} includes {literal}"))
        }
    } else if first_arg.is_empty() {
        Some(format!("call {callee} occurs"))
    } else {
        Some(format!("call {callee} includes {first_arg}"))
    }
}

pub(crate) fn split_typescript_assignment(text: &str) -> Option<(&str, &str)> {
    if text.contains("==") || text.contains("!=") || text.contains(">=") || text.contains("<=") {
        return None;
    }
    let (lhs, rhs) = text.split_once(" = ")?;
    Some((lhs.trim(), rhs.trim().trim_end_matches(';').trim()))
}

pub(crate) fn is_computed_field_construction(line_text: &str) -> bool {
    let text = line_text.trim();
    if let Some((lhs, _)) = split_typescript_assignment(text) {
        return lhs.contains('[') || lhs.contains(']');
    }
    contains_unquoted_shape(text, "{[") || contains_unquoted_shape(text, "{ [")
}

pub(crate) fn strip_typescript_control_prefix(line_text: &str) -> String {
    let mut text = line_text
        .trim()
        .trim_start_matches('}')
        .trim()
        .trim_end_matches('{')
        .trim()
        .to_string();
    for prefix in ["if", "else if", "while", "for", "case", "yield"] {
        if let Some(stripped) = text.strip_prefix(prefix) {
            text = stripped.trim().to_string();
            // `if (cond) return x;`: the statement after the closing paren is
            // not part of the condition, so a trailing-paren trim would leave
            // it in the right operand and the boundary would read as a call.
            if matches!(prefix, "if" | "else if" | "while")
                && let Some(condition) = leading_paren_group_before_statement(&text)
                && is_single_simple_comparison(condition)
            {
                text = condition.to_string();
            }
            break;
        }
    }
    text.trim_start_matches('(')
        .trim_end_matches(')')
        .trim()
        .trim_end_matches(';')
        .trim()
        .to_string()
}

/// The inside of a leading `( ... )` group that closes before the end of the
/// line and is followed by a statement (`(total > 100) return total - 10;`).
/// `None` when the group wraps the whole text, never closes, or holds an
/// unterminated quote, so those shapes keep the caller's existing trim.
fn leading_paren_group_before_statement(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('(')?;
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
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
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let statement = rest.get(idx + 1..)?.trim();
                    let has_statement = !statement.is_empty()
                        && statement != "{"
                        && statement != ";"
                        && !statement.starts_with("//");
                    return has_statement.then(|| rest.get(..idx).unwrap_or_default().trim());
                }
            }
            _ => {}
        }
    }
    None
}

/// The condition of a one-line `if` / `else if` whose test sits in a leading
/// `( … )` group followed by another statement on the same line, such as
/// `if (!freezeShallow(obj) || !deep) return obj`.
pub(crate) fn typescript_if_condition(line_text: &str) -> Option<String> {
    let line_text = one_line_function_first_statement(line_text).trim();
    let mut text = line_text.trim_start_matches('}').trim();
    for prefix in ["else if", "if"] {
        if let Some(stripped) = text.strip_prefix(prefix) {
            text = stripped.trim_start();
            break;
        }
    }
    leading_paren_group_before_statement(text)
        .map(str::trim)
        .map(str::to_string)
}

/// The condition of a one-line guard (`if (total > 100) return total - 10;`),
/// whitespace-insensitive, when the line carries a statement after a single
/// simple comparison. `None` for any other shape.
pub(crate) fn inline_guard_condition(line_text: &str) -> Option<String> {
    // A one-line function is read by its first statement, so an edit to the
    // statement after an unchanged guard is still recognised (#11487).
    let line_text = one_line_function_first_statement(line_text);
    let mut text = line_text.trim().trim_start_matches('}').trim();
    for prefix in ["else if", "if", "while"] {
        if let Some(stripped) = text.strip_prefix(prefix) {
            text = stripped.trim();
            break;
        }
    }
    let condition = leading_paren_group_before_statement(text)?;
    is_single_simple_comparison(condition)
        .then(|| condition.chars().filter(|ch| !ch.is_whitespace()).collect())
}

/// Exactly one comparison between two simple operands (`total >= 100`): no
/// `&&` / `||` clause that could skip the branch, and no arithmetic around
/// either side that would shift the boundary a test must hit.
fn is_single_simple_comparison(condition: &str) -> bool {
    COMPARISON_OPERATORS.iter().any(|operator| {
        condition.split_once(operator).is_some_and(|(left, right)| {
            is_simple_typescript_discriminator_operand(left.trim())
                && is_simple_typescript_discriminator_operand(right.trim())
        })
    })
}

/// The comparison operators the boundary discriminator probes, in probe
/// order. Shared by the discriminator, the changed-operator lookup, and the
/// `yield`-tail predicate shape so the operator sets cannot drift.
pub(crate) const COMPARISON_OPERATORS: [&str; 8] = ["===", "!==", ">=", "<=", "==", "!=", ">", "<"];

/// #4104-E2: a changed `yield <comparison>` tail in a generator owner is a
/// predicate boundary. Only a comparison tail classifies — a plain
/// `yield <value>` keeps the ambiguous fallback (`yield*` delegation never
/// matches, and any call shape stays fail-closed).
fn is_yield_comparison_predicate(leading: &str) -> bool {
    let Some(tail) = leading.strip_prefix("yield ") else {
        return false;
    };
    let tail = tail.trim_end_matches(';').trim();
    !tail.is_empty()
        && !tail.contains('(')
        && COMPARISON_OPERATORS.iter().any(|op| tail.contains(op))
}

/// Quote-aware operand normalization (#4104-E2): `?.` reads as plain member
/// access and `??` reads as the nullish-coalescing boundary comparison, but
/// only in code spans — the contents of string / template literals are left
/// untouched so a quoted `"a ?? b"` can never become a witnessable operand.
/// Returns the normalized expression and whether a `??` was seen OUTSIDE
/// quotes: only a code-span coalesce is a nullish boundary, so a quoted
/// occurrence (`"??"`) never arms the nullish-input witness path.
fn normalize_ts_comparison_operands(expression: &str) -> (String, bool) {
    let mut out = String::with_capacity(expression.len());
    let mut saw_nullish = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let chars: Vec<char> = expression.chars().collect();
    let mut idx = 0;
    while idx < chars.len() {
        let ch = chars[idx];
        if let Some(open) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            idx += 1;
            continue;
        }
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                out.push(ch);
                idx += 1;
            }
            '?' if chars.get(idx + 1) == Some(&'.') => {
                out.push('.');
                idx += 2;
            }
            '?' if chars.get(idx + 1) == Some(&'?') => {
                out.push_str("==");
                saw_nullish = true;
                idx += 2;
            }
            _ => {
                out.push(ch);
                idx += 1;
            }
        }
    }
    (out, saw_nullish)
}

/// Every comparison operator in the code spans of `expression`, as a byte
/// offset and the operator. String literals are skipped, so `"a>=b"` holds no
/// comparison; `=>` is an arrow, not a comparison.
pub(super) fn comparison_operators_in_code(expression: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut skip_until = 0;
    for (idx, ch) in expression.char_indices() {
        if idx < skip_until {
            continue;
        }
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
        if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
            continue;
        }
        let rest = expression.get(idx..).unwrap_or("");
        if rest.starts_with("=>") {
            skip_until = idx + 2;
            continue;
        }
        if let Some(operator) = COMPARISON_OPERATORS
            .iter()
            .find(|operator| rest.starts_with(**operator))
        {
            found.push((idx, *operator));
            skip_until = idx + operator.len();
        }
    }
    found
}

/// The whole quoted string literal that begins `text`, escapes honored.
fn leading_string_literal(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let mut escaped = false;
    for (idx, ch) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return text.get(..idx + 1);
        }
    }
    None
}

/// The whole quoted string literal that ends `text`.
fn trailing_string_literal(text: &str) -> Option<&str> {
    let quote = text
        .chars()
        .next_back()
        .filter(|ch| matches!(ch, '"' | '\''))?;
    let body = text.get(..text.len() - 1)?;
    let mut open = None;
    let mut search_end = body.len();
    while let Some(idx) = body.get(..search_end)?.rfind(quote) {
        let backslashes = body
            .get(..idx)?
            .chars()
            .rev()
            .take_while(|ch| *ch == '\\')
            .count();
        if backslashes % 2 == 0 {
            open = Some(idx);
            break;
        }
        search_end = idx;
    }
    text.get(open?..)
}

fn is_comparison_operand_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '(' | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
                | ':'
                | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '&'
                | '|'
                | '^'
                | '<'
                | '>'
        )
}

/// Whether `rest`, the text right after an operand, continues that operand
/// into arithmetic, a bitwise operation, a call or an index. A logical
/// `&&`/`||` or a closing bracket ends the operand.
fn continues_computed_operand(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.starts_with(['+', '-', '*', '/', '%', '^', '~', '(', '['])
        || rest.starts_with("<<")
        || rest.starts_with(">>")
        || (rest.starts_with('&') && !rest.starts_with("&&"))
        || (rest.starts_with('|') && !rest.starts_with("||"))
}

/// Whether `prefix`, the text right before an operand, makes that operand
/// the right side of arithmetic or a bitwise operation.
fn ends_computed_operand(prefix: &str) -> bool {
    let prefix = prefix.trim_end();
    prefix.ends_with(['+', '-', '*', '/', '%', '^', '~'])
        || prefix.ends_with("<<")
        || prefix.ends_with(">>")
        || (prefix.ends_with('&') && !prefix.ends_with("&&"))
        || (prefix.ends_with('|') && !prefix.ends_with("||"))
}

/// The operand directly left of a comparison operator, keeping a unary minus
/// (`-1 < n` reads `-1`, #17329). `None` when the operand is part of a larger
/// expression (`b - 1 < n`, `2 * n < 10`, `f(x) < n`): naming only its last
/// token would name an input the guard never compares.
pub(super) fn comparison_operand_before(expression: &str, operator_start: usize) -> Option<String> {
    let left = expression.get(..operator_start)?.trim_end();
    // A quoted literal is one operand whatever it holds; splitting it at an
    // embedded `-` or space would name a truncated value (#11256).
    // A literal that ends a concatenation (`prefix + "a" === kind`) is part
    // of a larger operand, so it names nothing (#17365).
    if let Some(literal) = trailing_string_literal(left) {
        let prefix = left.get(..left.len() - literal.len())?;
        if ends_computed_operand(prefix) {
            return None;
        }
        return Some(literal.to_string());
    }
    let start = left
        .trim_end_matches(|ch| !is_comparison_operand_delimiter(ch))
        .len();
    let operand = left.get(start..)?.trim();
    if operand.is_empty() {
        return None;
    }
    let prefix = left.get(..start)?.trim_end();
    let (sign, prefix) = match prefix.strip_suffix('-') {
        Some(rest) if typescript_minus_is_unary(rest) => ("-", rest.trim_end()),
        Some(_) => return None,
        None => ("", prefix),
    };
    if ends_computed_operand(prefix) {
        return None;
    }
    Some(format!("{sign}{operand}"))
}

/// The operand directly right of a comparison operator, keeping a unary
/// minus (`n < -1` reads `-1`, not `1`, #17329). `None` when the operand
/// continues into arithmetic, a call or an index (`n < b - 1`, `n < f(x)`).
fn comparison_operand_after(expression: &str, operator_end: usize) -> Option<String> {
    let right = expression.get(operator_end..)?.trim_start();
    if right.starts_with(['"', '\'']) {
        let literal = leading_string_literal(right)?;
        // `kind === "a" + suffix` compares the concatenation, not `"a"` (#17365).
        if continues_computed_operand(right.get(literal.len()..)?) {
            return None;
        }
        return Some(literal.to_string());
    }
    let (sign, unsigned) = match right.strip_prefix('-') {
        Some(rest) => ("-", rest.trim_start()),
        None => ("", right),
    };
    let end = unsigned
        .find(is_comparison_operand_delimiter)
        .unwrap_or(unsigned.len());
    let operand = unsigned.get(..end)?.trim();
    if operand.is_empty() {
        return None;
    }
    if continues_computed_operand(unsigned.get(end..)?) {
        return None;
    }
    Some(format!("{sign}{operand}"))
}

/// Whether a `-` that follows `before` is a sign rather than subtraction.
fn typescript_minus_is_unary(before: &str) -> bool {
    let before = before.trim_end();
    match before.chars().next_back() {
        None => true,
        Some(ch)
            if crate::analysis::is_name_letter(ch)
                || matches!(ch, '_' | '$' | ')' | ']' | '}' | '.' | '"' | '\'' | '`') =>
        {
            let word = before
                .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
                .next()
                .unwrap_or("");
            // `foo.delete - 1` subtracts from a property that shares a
            // keyword's name; only a bare keyword makes the `-` a sign.
            let property = before
                .get(..before.len() - word.len())
                .is_some_and(|head| head.trim_end().ends_with('.'));
            !property
                && matches!(
                    word,
                    "return"
                        | "typeof"
                        | "case"
                        | "in"
                        | "of"
                        | "void"
                        | "yield"
                        | "await"
                        | "else"
                        | "delete"
                        | "instanceof"
                        | "throw"
                )
        }
        Some(_) => true,
    }
}

/// An operand without its unary minus, for the simple-operand check.
fn unsigned_operand(value: &str) -> &str {
    value.strip_prefix('-').unwrap_or(value)
}

fn is_simple_typescript_discriminator_operand(value: &str) -> bool {
    oxc_syntax::identifier::is_identifier_name(value)
        || (!value.is_empty()
            && value.chars().all(|ch| {
                crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '.' | '"' | '\'')
            }))
}

fn is_simple_typescript_object_key(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

fn operand_looks_like_call(value: &str) -> bool {
    value.contains('(') || value.contains(')')
}

pub(super) fn typescript_call_parts(line_text: &str) -> Option<(String, String)> {
    let mut text = line_text
        .trim()
        .strip_prefix("await ")
        .unwrap_or(line_text.trim())
        .trim();
    text = text.strip_prefix("void ").unwrap_or(text).trim();
    let text = text.trim_end_matches(';').trim();
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open {
        return None;
    }
    let callee = text.get(..open)?.trim();
    if callee.is_empty()
        || !callee
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.')
    {
        return None;
    }
    let args = text.get(open + 1..close)?.trim();
    Some((callee.to_string(), args.to_string()))
}

pub(crate) fn is_computed_member_call(line_text: &str) -> bool {
    let text = line_text.trim();
    ["](", "]?.", "?.["]
        .iter()
        .any(|shape| contains_unquoted_shape(text, shape))
}

pub(crate) fn contains_unquoted_shape(text: &str, shape: &str) -> bool {
    text.match_indices(shape).any(|(idx, _)| {
        !line_prefix_looks_like_comment_or_string(text, idx) && !inside_block_comment(text, idx)
    })
}

fn first_typescript_string_literal(text: &str) -> Option<String> {
    let mut start = None;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' || ch == '\'' || ch == '`' {
            start = Some((idx, ch));
            break;
        }
    }
    let (start_idx, quote) = start?;
    escaped = false;
    for (relative_idx, ch) in text[start_idx + quote.len_utf8()..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            let end_idx = start_idx + quote.len_utf8() + relative_idx + quote.len_utf8();
            return text.get(start_idx..end_idx).map(str::to_string);
        }
    }
    None
}

/// Post-hoc collision de-dup over the adapter's diff-mode findings,
/// mirroring the Rust path's `dedup_probe_ids` (analysis/probes/diff.rs).
///
/// Probe ids are content-addressed over (path, family, owner, normalized
/// expression) with no line number, so two identical added lines in the
/// same owner (a repeated `total += 1;`, duplicate `if (x > 0) {` guard,
/// …) collide on one id. The 2nd+ occurrences of a colliding id get
/// `.2`, `.3`, … — the first keeps its ordinal-1 id, so single-line
/// fixtures stay stable. Distinct expressions that share only the
/// eight-hex fingerprint (#8838) rank by their full payload digest instead
/// of diff order, so each keeps the same id whichever the diff lists first.
/// Without this pass the packet projection's `finding.id` dedupe
/// fingerprint collapses two distinct changed lines into one, or aliases
/// receipts for two different lines. Evidence lines captured before this
/// pass keep the base content fingerprint — both occurrences genuinely
/// share the same (path, family, owner, expression) content; the ordinal
/// only disambiguates identity, matching the Rust path's behavior.
pub(crate) fn dedup_typescript_probe_ids(
    findings: &mut [Finding],
    minted_owners: &std::collections::HashMap<usize, String>,
) {
    let keyed = findings
        .iter()
        .enumerate()
        .map(|(index, finding)| {
            let probe = &finding.probe;
            // Every TypeScript producer minted its id over
            // `normalize_expression(probe.expression)` and an owner: the
            // probe's own, or the one a finding was minted with instead
            // (`minted_owners`, by finding index): the `Enum::Member` of an
            // enum member, the constant of an object method.
            let owner = minted_owners
                .get(&index)
                .map(String::as_str)
                .or_else(|| probe.owner.as_ref().map(|owner| owner.0.as_str()))
                .unwrap_or("");
            let expression = probes::normalize_expression(&probe.expression);
            (
                probe.id.0.clone(),
                probes::collision_rank_key(&probe.id.0, owner, &expression),
            )
        })
        .collect::<Vec<_>>();
    let entries = keyed
        .iter()
        .map(|(base, key)| (base.as_str(), *key))
        .collect::<Vec<_>>();
    for (finding, ordinal) in findings
        .iter_mut()
        .zip(probes::collision_ordinals(&entries))
    {
        if ordinal > 1 {
            let suffixed = format!("{}.{}", finding.probe.id.0, ordinal);
            finding.probe.id.0 = suffixed.clone();
            finding.id = suffixed;
        }
    }
}

/// The one field of a single-line returned object literal whose value
/// changed (RIPR-SPEC-0243 rule 17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptChangedField {
    pub(crate) key: String,
    /// The new value's source text.
    pub(crate) value: String,
    /// The old value's source text.
    pub(crate) old_value: String,
}

/// #14858: members a number or boolean primitive answers through
/// `Number.prototype`, `Boolean.prototype` and `Object.prototype`.
const PRIMITIVE_PROTOTYPE_MEMBERS: &[&str] = &[
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toExponential",
    "toFixed",
    "toLocaleString",
    "toPrecision",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// #14858: a literal whose evaluation has no effect and depends on nothing:
/// a number, a quoted string without interpolation, `true`, `false`, `null`
/// or `undefined`.
fn is_plain_literal_value(text: &str) -> bool {
    let text = text.trim();
    if matches!(text, "null" | "undefined") || is_number_or_boolean_literal(text) {
        return true;
    }
    let mut chars = text.chars();
    match (chars.next(), text.chars().last()) {
        (Some(open @ ('"' | '\'')), Some(close)) if open == close && text.len() >= 2 => text
            .get(1..text.len() - 1)
            .is_some_and(|inner| !inner.contains(open) && !inner.contains('\\')),
        _ => false,
    }
}

/// #14858: a decimal number literal (`3`, `-1.5`, `1_000`) or `true`/`false`.
fn is_number_or_boolean_literal(text: &str) -> bool {
    if matches!(text, "true" | "false") {
        return true;
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty()
        && digits.starts_with(|character: char| character.is_ascii_digit())
        && digits
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.' || character == '_')
}

impl TypeScriptChangedField {
    /// #14858: the child keys of this field's value that the change moves, when
    /// the new value is an object literal of simple `key: value` members.
    /// `None` when the new value is not such a literal, so the caller cannot
    /// say which children moved and keeps the existing credit.
    ///
    /// A child moved when its value differs from the old literal's same key.
    /// A key the old literal had and the new one dropped is moved too.
    ///
    /// When the old value is a number or boolean literal, every new child is
    /// new, and so is every member the old primitive answered through its
    /// prototype (`toFixed`, `valueOf`, ...): such a read changed from that
    /// member to the new child. Any other old value (a string, an array,
    /// `null`, an expression) has members or behavior this check does not
    /// model (`.length`, a throw), so it reads `None` and keeps the credit.
    ///
    /// Every member of each literal must be a plain literal value (a number, a
    /// string, `true`, `false`, `null`, `undefined`) and none may be
    /// `__proto__`: an initializer with effects (`n: (counter = 5)`) or a
    /// prototype entry can change a child whose text is unchanged, so either
    /// reads `None` and keeps the credit.
    pub(crate) fn changed_children(&self) -> Option<Vec<String>> {
        let members = |value: &str| {
            let fields = returned_object_fields(&format!("return {value}"))?;
            fields
                .iter()
                .all(|(key, value)| key != "__proto__" && is_plain_literal_value(value))
                .then_some(fields)
        };
        let new = members(self.value.as_str())?;
        if returned_object_fields(&format!("return {}", self.old_value)).is_some()
            && members(self.old_value.as_str()).is_none()
        {
            return None;
        }
        let Some(old) = members(self.old_value.as_str()) else {
            if !is_number_or_boolean_literal(self.old_value.trim()) {
                return None;
            }
            let mut moved: Vec<String> = new.into_iter().map(|(key, _)| key).collect();
            moved.extend(
                PRIMITIVE_PROTOTYPE_MEMBERS
                    .iter()
                    .map(|name| (*name).to_string()),
            );
            return Some(moved);
        };
        let mut moved: Vec<String> = new
            .iter()
            .filter(|(key, value)| {
                old.iter()
                    .find(|(old_key, _)| old_key == key)
                    .is_none_or(|(_, old_value)| old_value != value)
            })
            .map(|(key, _)| key.clone())
            .collect();
        moved.extend(
            old.iter()
                .filter(|(key, _)| !new.iter().any(|(new_key, _)| new_key == key))
                .map(|(key, _)| key.clone()),
        );
        Some(moved)
    }
}

/// Every field of `return { a: 1, b: 2 }` whose value changed against the old
/// line: both lines return a literal of simple `key: value` fields with the
/// same keys in the same order. A shorthand or spread member, a computed key,
/// a different key list or fewer than two fields read `None`, so the caller
/// keeps the first-field reading. `Some(vec![])` means the shapes match and no
/// value differs.
///
/// #14857: the caller needs the whole set, not just the single-field case, so
/// a change that moves two values on one line can still tell a read of a
/// changed field from a read of an untouched sibling.
pub(crate) fn ts_changed_object_fields(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<Vec<TypeScriptChangedField>> {
    let old = returned_object_fields(old_line?)?;
    let new = returned_object_fields(new_line)?;
    if old.len() != new.len() || old.len() < 2 {
        return None;
    }
    let mut changed = Vec::new();
    for ((old_key, old_value), (new_key, new_value)) in old.into_iter().zip(new) {
        if old_key != new_key {
            return None;
        }
        if old_value != new_value {
            changed.push(TypeScriptChangedField {
                key: new_key,
                value: new_value,
                old_value,
            });
        }
    }
    Some(changed)
}

/// #17981: [`ts_changed_object_fields`] for a literal written over several
/// lines, one field per line (the common formatter layout). The changed line
/// holds one field of `return {` ... `}` (or of an arrow's `=> ({` ... `})`
/// body); the statement's lines are joined into the one-line spelling, once
/// with the old line and once with the new, and read by the same rule, so
/// both layouts name the same changed field.
///
/// `changed_index` is the changed line's 0-indexed offset in `owner_source`.
/// `None` (the caller keeps the existing credit) when:
///
/// - the changed line is not one whole direct field of such a literal;
/// - the literal is not the owner's own result: anything but the owner's body
///   and plain control-flow blocks encloses the `return` (a nested function's
///   literal can be remapped before it leaves the owner);
/// - the changed value, old or new, may have an effect (a call, `(role =
///   "x")`, `n++`): a later field can read what it wrote;
/// - a block comment sits in the statement, or the joined text is not a
///   literal of simple `key: value` fields.
pub(crate) fn ts_changed_multiline_object_fields(
    owner_source: Option<&str>,
    changed_index: Option<usize>,
    old_line: Option<&str>,
    new_line: &str,
) -> Option<Vec<TypeScriptChangedField>> {
    let old_line = old_line?;
    let changed = changed_index?;
    let lines: Vec<&str> = owner_source?.lines().collect();
    if lines.get(changed).map(|line| line.trim()) != Some(new_line.trim()) {
        return None;
    }
    if field_text_may_write(old_line) || field_text_may_write(new_line) {
        return None;
    }
    // One whole field on the changed line, before and after.
    let whole_field = |line: &str| {
        returned_object_fields(&format!("return {{ {} }}", line.trim()))
            .is_some_and(|fields| fields.len() == 1)
    };
    if !whole_field(old_line) || !whole_field(new_line) {
        return None;
    }
    // Scan the owner's text: open brackets with the line that opened each,
    // quote state, and each line's text without its `//` comment.
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut quote: Option<char> = None;
    let mut code: Vec<&str> = Vec::with_capacity(lines.len());
    // (first line, bracket depth outside the literal, arrow-body form)
    let mut statement: Option<(usize, usize, bool)> = None;
    let mut end = None;
    'owner: for (index, line) in lines.iter().enumerate() {
        if index == changed {
            if quote.is_some() {
                return None;
            }
            statement = Some(multiline_literal_statement(&open, &code)?);
        }
        let mut escaped = false;
        let mut previous = None;
        let mut code_end = line.len();
        for (offset, character) in line.char_indices() {
            if let Some(opened) = quote {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == opened {
                    quote = None;
                }
                previous = None;
                continue;
            }
            match character {
                '/' if previous == Some('/') => {
                    code_end = offset.checked_sub(1)?;
                    break;
                }
                '*' if previous == Some('/') => return None,
                '"' | '\'' | '`' => quote = Some(character),
                '(' | '[' | '{' => open.push((character, index)),
                ')' | ']' | '}' => {
                    open.pop()?;
                    if let Some((_, outside, _)) = statement
                        && open.len() == outside
                    {
                        end = Some(index);
                        code.push(line.get(..code_end)?.trim());
                        break 'owner;
                    }
                }
                _ => {}
            }
            previous = Some(character);
        }
        // Only a template literal runs past the end of its line.
        if quote.is_some_and(|opened| opened != '`') {
            return None;
        }
        code.push(line.get(..code_end)?.trim());
    }
    let (start, _, arrow_body) = statement?;
    let end = end?;
    if end <= changed {
        return None;
    }
    // The literal ends its statement: nothing is chained onto it.
    let closes: &[&str] = if code.get(start)?.ends_with("({") {
        &["})", "});"]
    } else {
        &["}", "};"]
    };
    if !closes.contains(code.get(end)?) {
        return None;
    }
    let joined = |replacement: &str| {
        (start..=end)
            .map(|index| {
                if index == changed {
                    replacement.trim()
                } else if index == start && arrow_body {
                    "return ({"
                } else {
                    code.get(index).copied().unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    ts_changed_object_fields(Some(&joined(old_line)), &joined(new_line))
}

/// #17981: the statement whose literal holds the changed line as a direct
/// field, from the brackets open at that line's start: the line that opened
/// the literal, the bracket depth outside the statement's literal, and
/// whether it is an arrow's `=> ({` body rather than a `return`.
///
/// `None` unless the literal is the owner's own result: a `return {` /
/// `return ({` enclosed only by the owner's body and plain control-flow
/// blocks, or the `=> ({` body of the owner's own single arrow.
fn multiline_literal_statement(
    open: &[(char, usize)],
    code: &[&str],
) -> Option<(usize, usize, bool)> {
    let (&(bracket, start), outer) = open.split_last()?;
    if bracket != '{' {
        return None;
    }
    let text = *code.get(start)?;
    let wrapped = |outer: &[(char, usize)]| match outer.split_last() {
        Some((&('(', line), rest)) if line == start => Some(rest.len()),
        _ => None,
    };
    let (outside, arrow_body) = if text == "return {" {
        (outer.len(), false)
    } else if text == "return ({" {
        (wrapped(outer)?, false)
    } else if text.ends_with("=> ({") && text.matches("=>").count() == 1 {
        let outside = wrapped(outer)?;
        if outside != 0 {
            return None;
        }
        (outside, true)
    } else {
        return None;
    };
    if arrow_body {
        return Some((start, outside, true));
    }
    // The owner's body first, then only control-flow blocks.
    let (body, blocks) = open.get(..outside)?.split_first()?;
    if body.0 != '{' {
        return None;
    }
    const BLOCK_HEADS: &[&str] = &[
        "if ",
        "if(",
        "} else",
        "else ",
        "else{",
        "for ",
        "for(",
        "while ",
        "while(",
        "try ",
        "try{",
        "} catch",
        "} finally",
        "switch ",
        "switch(",
        "do ",
        "do{",
    ];
    // Each block is the one bracket its head line leaves open, and the head
    // opens no function: `if (c) inner = () => {` is not a control-flow block.
    let mut previous_line = body.1;
    for (bracket, line) in blocks {
        let head = *code.get(*line)?;
        if *bracket != '{'
            || *line == previous_line
            || !head.ends_with('{')
            || head.contains("=>")
            || head.contains("function")
            || !BLOCK_HEADS.iter().any(|word| head.starts_with(word))
        {
            return None;
        }
        previous_line = *line;
    }
    Some((start, outside, false))
}

/// #17981: whether evaluating a field's text may have an effect a sibling
/// field can read: a call or any other parenthesis (`set("x")`, `new X()`),
/// `++`, `--`, or an `=` that is not part of a comparison or an arrow.
/// Text-level, so a quoted `(` or `=` counts too; the caller then keeps the
/// existing credit.
pub(super) fn field_text_may_write(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        let previous = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
        let next = bytes.get(index + 1).copied();
        match byte {
            b'(' => true,
            b'+' | b'-' => next == Some(*byte),
            b'=' => {
                !matches!(previous, Some(b'=' | b'!' | b'<' | b'>'))
                    && !matches!(next, Some(b'=' | b'>'))
            }
            _ => false,
        }
    })
}

/// The one changed field of `return { a: 1, b: 2 }` against the old line.
/// `None` when the shape is not a simple literal, or when two or more values
/// differ (the caller then reads [`ts_changed_object_fields`]).
///
/// Production reads the whole set; this single-field form is kept for the
/// unit tests that pin the shape contract.
#[cfg(test)]
pub(crate) fn ts_changed_object_field(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedField> {
    let mut changed = ts_changed_object_fields(old_line, new_line)?;
    if changed.len() == 1 {
        changed.pop()
    } else {
        None
    }
}

/// The unchanged shorthand in an ordinary two-member return. A numeric literal
/// cannot mutate the binding read by the shorthand as the object is built.
pub(crate) fn ts_unchanged_shorthand_sibling<'a>(
    old_line: Option<&str>,
    new_line: &'a str,
) -> Option<&'a str> {
    fn pair(line: &str) -> Option<(&str, &str, &str)> {
        let (field, sibling) = returned_object_body(line)?.split_once(',')?;
        let (key, value) = field.split_once(':')?;
        let (key, value, sibling) = (key.trim(), value.trim(), sibling.trim());
        (value_hiding_guard::is_plain_identifier(key)
            && key != "__proto__"
            && value_hiding_guard::is_plain_identifier(sibling)
            && key != sibling
            && !value.is_empty()
            && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some((key, value, sibling))
    }

    let (old_key, old_value, old_sibling) = pair(old_line?)?;
    let (key, value, sibling) = pair(new_line)?;
    (key == old_key && sibling == old_sibling && value != old_value).then_some(sibling)
}

fn returned_object_body(line: &str) -> Option<&str> {
    let text = line.trim().trim_end_matches(';').trim();
    let expression = text.strip_prefix("return ")?.trim();
    let expression = expression
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(expression)
        .trim();
    expression.strip_prefix('{')?.strip_suffix('}')
}

/// The top-level comma-separated members of the object literal a `return`
/// line returns; `None` when the line is not one balanced literal.
fn returned_object_pieces(line: &str) -> Option<Vec<&str>> {
    let body = returned_object_body(line)?;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    let mut pieces = Vec::new();
    for (index, ch) in body.char_indices() {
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
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                pieces.push(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    pieces.push(&body[start..]);
    Some(pieces)
}

/// `(key, value)` per field of the object literal a `return` line returns,
/// split at top-level commas; `None` when the line is not exactly one
/// literal of simple `key: value` fields.
pub(super) fn returned_object_fields(line: &str) -> Option<Vec<(String, String)>> {
    let pieces = returned_object_pieces(line)?;
    let mut fields = Vec::new();
    for piece in pieces {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        let (key, value) = piece.split_once(':')?;
        let key = key.trim();
        if !is_simple_typescript_object_key(key) || value.trim().is_empty() {
            return None;
        }
        fields.push((key.to_string(), value.trim().to_string()));
    }
    Some(fields)
}

/// #18007: the fields of a one-line returned object literal that an edit
/// adding, removing or renaming a key, or adding, removing or changing a
/// spread member, provably leaves alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptObjectKeyChange {
    /// Keys present in both versions with the same value that no changed
    /// spread member can override: each sits after every spread member
    /// that changed.
    pub(crate) untouched: Vec<String>,
    /// Keys added, removed, renamed or given a new value.
    pub(crate) touched: Vec<String>,
}

/// One member of a returned object literal.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ObjectMember {
    /// `key: value`, or a shorthand `key` (value = key).
    Field(String, String),
    /// `...expr`, as written.
    Spread(String),
}

fn returned_object_members(line: &str) -> Option<Vec<ObjectMember>> {
    let mut members = Vec::new();
    for piece in returned_object_pieces(line)? {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        if let Some(spread) = piece.strip_prefix("...") {
            let spread = spread.trim();
            if spread.is_empty() {
                return None;
            }
            members.push(ObjectMember::Spread(spread.to_string()));
            continue;
        }
        let (key, value) = match piece.split_once(':') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (piece, piece),
        };
        if !is_simple_typescript_object_key(key) || value.is_empty() {
            return None;
        }
        members.push(ObjectMember::Field(key.to_string(), value.to_string()));
    }
    Some(members)
}

/// The key-level change between two one-line returned literals. `None` when
/// either line is not such a literal, a key repeats, the key list and
/// spread members are the same (a value-only edit, read by
/// [`ts_changed_object_fields`]), or no field is provably untouched.
pub(crate) fn ts_object_key_change(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptObjectKeyChange> {
    let old = returned_object_members(old_line?)?;
    let new = returned_object_members(new_line)?;
    let keys = |members: &[ObjectMember]| -> Vec<String> {
        members
            .iter()
            .filter_map(|member| match member {
                ObjectMember::Field(key, _) => Some(key.clone()),
                ObjectMember::Spread(_) => None,
            })
            .collect()
    };
    let spreads = |members: &[ObjectMember]| -> Vec<String> {
        members
            .iter()
            .filter_map(|member| match member {
                ObjectMember::Spread(text) => Some(text.clone()),
                ObjectMember::Field(..) => None,
            })
            .collect()
    };
    let (old_keys, new_keys) = (keys(&old), keys(&new));
    let unique = |keys: &[String]| {
        let mut sorted = keys.to_vec();
        sorted.sort();
        sorted.windows(2).all(|pair| pair[0] != pair[1])
    };
    if !unique(&old_keys) || !unique(&new_keys) {
        return None;
    }
    let spreads_changed = spreads(&old) != spreads(&new);
    if old_keys == new_keys && !spreads_changed {
        return None;
    }
    let value_of = |members: &[ObjectMember], key: &str| {
        members.iter().find_map(|member| match member {
            ObjectMember::Field(field, value) if field == key => Some(value.clone()),
            _ => None,
        })
    };
    // The spread expressions that follow a key in a literal, in order; any
    // of them may override it. `None` when the key is absent.
    let spreads_after = |members: &[ObjectMember], key: &str| {
        let position = members
            .iter()
            .position(|member| matches!(member, ObjectMember::Field(field, _) if field == key))?;
        Some(
            members[position..]
                .iter()
                .filter_map(|member| match member {
                    ObjectMember::Spread(text) => Some(text.clone()),
                    ObjectMember::Field(..) => None,
                })
                .collect::<Vec<_>>(),
        )
    };
    let mut untouched = Vec::new();
    let mut touched = Vec::new();
    for key in old_keys.iter().chain(new_keys.iter()) {
        if untouched.contains(key) || touched.contains(key) {
            continue;
        }
        let same_value = matches!(
            (value_of(&old, key), value_of(&new, key)),
            (Some(old_value), Some(new_value)) if old_value == new_value
        );
        // A field that moves across any spread changes which value wins even
        // when the spread text itself is the same, so the spreads that follow
        // it must match in both literals; when the spread members changed,
        // only a field no spread follows is left alone.
        let (old_after, new_after) = (spreads_after(&old, key), spreads_after(&new, key));
        let shielded = old_after == new_after
            && (!spreads_changed || new_after.as_ref().is_some_and(Vec::is_empty));
        if same_value && shielded {
            untouched.push(key.clone());
        } else {
            touched.push(key.clone());
        }
    }
    (!untouched.is_empty()).then_some(TypeScriptObjectKeyChange { untouched, touched })
}
