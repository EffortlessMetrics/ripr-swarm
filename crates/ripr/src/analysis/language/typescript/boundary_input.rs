//! Boundary input derivation for a changed TypeScript predicate (#4215 follow-up).
//!
//! A changed comparison `amount >= DISCOUNT_THRESHOLD` names the missing
//! discriminator `amount == DISCOUNT_THRESHOLD`. The repair-packet projection
//! can only hand an agent a concrete target when it knows which call input
//! hits that boundary. This module derives that input from the owner's own
//! module, and only when nothing in the module could make the derived input
//! wrong:
//!
//! - one side of the discriminator is the owner's positional parameter
//!   (plain binding, no rest or destructuring), and the owner never writes,
//!   redeclares, or shadows that name after its signature;
//! - the other side is a plain integer literal, or an UPPER_CASE name bound
//!   exactly once in the module, at the top level, by an immutable
//!   `const NAME = <integer literal>` — and every other occurrence of that
//!   name in the module is a plain read (no parameter, local, catch, import,
//!   function, class, enum, or destructuring binding of the same name).
//!
//! - the changed line runs on every call: the module's line at the changed
//!   line number equals the diff's changed line (the tree at `--root` is
//!   read as the diff's post-image), and it sits at the top level of a
//!   block-bodied owner, after no `return`/`throw`/`break`/`continue`/`yield`,
//!   loop, or `await`, and inside no nested block; it starts a fresh
//!   statement, and that statement opens with the comparison (`if (`,
//!   `return`, or `const|let|var NAME =` directly before its first side). A
//!   helper call before the line that throws or never returns for the
//!   boundary value is a static limit this does not see, as is any earlier
//!   statement that throws for the boundary value.
//!
//! The module rules run on the oxc token stream, so comments, strings,
//! templates, and regular expressions never pass for code there; the changed
//! line itself must compare the parameter and the operand as whole sides and
//! carry no literal or comment span at all. Anything the rules do not
//! positively recognize fails closed: no evidence line, and the projection
//! keeps the packet non-delegatable.

use super::*;
use oxc_ast_visit::Visit;
use oxc_parser::Kind;
use oxc_parser::config::TokensParserConfig;

/// Evidence prefix consumed by the TypeScript repair-packet projection.
pub(crate) const TYPESCRIPT_BOUNDARY_INPUT_PREFIX: &str = "typescript_boundary_input: ";

/// Evidence prefix for a changed comparison between two owner parameters
/// (#4759), consumed by the same projection.
pub(crate) const TYPESCRIPT_BOUNDARY_PARAMETERS_PREFIX: &str = "typescript_boundary_parameters: ";

/// Evidence prefix for a changed comparison of an owner parameter with
/// `null`, `undefined`, `true` or `false` (#21888), consumed by the same
/// projection.
pub(crate) const TYPESCRIPT_BOUNDARY_KEYWORD_PREFIX: &str = "typescript_boundary_keyword: ";

/// The statically derived call input that hits a changed predicate boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TypeScriptBoundaryInput {
    /// The owner parameter the changed comparison reads.
    pub(crate) parameter: String,
    /// Its positional index in the owner signature.
    pub(crate) index: usize,
    /// The other discriminator operand, as written (`DISCOUNT_THRESHOLD`, `100`).
    pub(crate) operand: String,
    /// The integer value that operand resolves to.
    pub(crate) value: i64,
}

impl TypeScriptBoundaryInput {
    pub(crate) fn evidence_line(&self) -> String {
        format!(
            "{TYPESCRIPT_BOUNDARY_INPUT_PREFIX}parameter={};index={};operand={};value={}",
            self.parameter, self.index, self.operand, self.value
        )
    }
}

/// A changed comparison whose two sides are both owner parameters
/// (`amount >= threshold`, #4759). No value is known here: the call's own
/// arguments at the two positions decide whether it hits the boundary, and
/// the projection reads them from the observed call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TypeScriptBoundaryParameters {
    /// The parameter on the discriminator's left side.
    pub(crate) parameter: String,
    /// Its positional index in the owner signature.
    pub(crate) index: usize,
    /// The parameter on the discriminator's right side.
    pub(crate) operand: String,
    /// Its positional index in the owner signature.
    pub(crate) operand_index: usize,
}

impl TypeScriptBoundaryParameters {
    pub(crate) fn evidence_line(&self) -> String {
        format!(
            "{TYPESCRIPT_BOUNDARY_PARAMETERS_PREFIX}parameter={};index={};operand={};operand_index={}",
            self.parameter, self.index, self.operand, self.operand_index
        )
    }
}

/// The statically derived boundary of a changed predicate: a call input
/// that hits it, or the two parameters whose equal values hit it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TypeScriptBoundaryFact {
    Input(TypeScriptBoundaryInput),
    Parameters(TypeScriptBoundaryParameters),
}

impl TypeScriptBoundaryFact {
    pub(crate) fn evidence_line(&self) -> String {
        match self {
            Self::Input(input) => input.evidence_line(),
            Self::Parameters(parameters) => parameters.evidence_line(),
        }
    }

    /// Whether one owner call with these (constant-substituted) arguments
    /// hits the boundary: `Some(true)` at it, `Some(false)` definitely off
    /// it, `None` when an argument the comparison reads is not a plain
    /// integer literal (absent, spread, computed, negative, non-integer).
    pub(crate) fn call_hits_boundary(&self, arguments: &[String]) -> Option<bool> {
        let read = |index: usize| -> Option<i64> {
            // A spread at or before the read position moves every later
            // argument by an unknown amount.
            if arguments
                .iter()
                .take(index + 1)
                .any(|argument| argument.trim_start().starts_with("..."))
            {
                return None;
            }
            integer_literal(arguments.get(index)?).filter(|value| is_safe_number_integer(*value))
        };
        match self {
            Self::Input(input) => {
                if !is_safe_number_integer(input.value) {
                    return None;
                }
                Some(read(input.index)? == input.value)
            }
            Self::Parameters(parameters) => {
                Some(read(parameters.index)? == read(parameters.operand_index)?)
            }
        }
    }
}

/// A JavaScript `number` holds integers exactly only within
/// `Number.MAX_SAFE_INTEGER`; beyond it two distinct literals can run as one
/// value, so an exact comparison there establishes nothing.
pub(super) fn is_safe_number_integer(value: i64) -> bool {
    value.unsigned_abs() < (1 << 53)
}

/// The boundary input for a changed predicate line, read from the owner's
/// module through the workspace root, as its evidence line. `None` whenever
/// any rule fails.
pub(crate) fn ts_boundary_fact_for_change(
    probe_shape: &TypeScriptProbeShape,
    line: usize,
    line_text: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<TypeScriptBoundaryFact> {
    if !probe_shape.specific || probe_shape.family != ProbeFamily::Predicate {
        return None;
    }
    let root = workspace_root?;
    let source =
        super::bounded_read::normalize_crlf(super::read_source_text(&root.join(&owner.file))?);
    ts_boundary_fact_in_source(&source, line, line_text, owner)
}

/// [`ts_boundary_fact_for_change`] over an already-read module source.
pub(crate) fn ts_boundary_fact_in_source(
    source: &str,
    line: usize,
    line_text: &str,
    owner: &TypeScriptOwner,
) -> Option<TypeScriptBoundaryFact> {
    ts_boundary_input_in_source(source, line, line_text, owner)
        .map(TypeScriptBoundaryFact::Input)
        .or_else(|| {
            ts_boundary_parameters_in_source(source, line, line_text, owner)
                .map(TypeScriptBoundaryFact::Parameters)
        })
}

/// One discriminator side as written, with its owner-parameter index.
type DiscriminatorSide = (String, Option<usize>);

/// The changed line's `==` discriminator split into its two sides, with the
/// owner-parameter index of each side. `None` for a nullish discriminator or
/// an owner without a fixed positional signature.
fn discriminator_sides(
    line_text: &str,
    owner: &TypeScriptOwner,
) -> Option<(DiscriminatorSide, DiscriminatorSide)> {
    let (boundary, nullish) = typescript_boundary_discriminator_with_shape(line_text)?;
    if nullish {
        return None;
    }
    let (left, right) = boundary.split_once(" == ")?;
    let (left, right) = (left.trim(), right.trim());
    // `params` is recorded only for a fixed positional signature of plain
    // bindings.
    owner.arity?;
    let param_index = |operand: &str| owner.params.iter().position(|param| param == operand);
    Some((
        (left.to_string(), param_index(left)),
        (right.to_string(), param_index(right)),
    ))
}

/// [`ts_boundary_fact_for_change`] over an already-read module source, for
/// a comparison between one parameter and a literal or module constant.
pub(crate) fn ts_boundary_input_in_source(
    source: &str,
    line: usize,
    line_text: &str,
    owner: &TypeScriptOwner,
) -> Option<TypeScriptBoundaryInput> {
    let ((left, left_index), (right, right_index)) = discriminator_sides(line_text, owner)?;
    // Exactly one side may name a parameter.
    let (parameter, index, operand) = match (left_index, right_index) {
        (Some(index), None) => (left, index, right),
        (None, Some(index)) => (right, index, left),
        _ => return None,
    };
    if !comparison_has_whole_sides(
        boundary_comparison_line(line_text, owner),
        &parameter,
        &operand,
    ) {
        return None;
    }
    let literal = integer_literal(&operand);
    let constant = if literal.is_none() {
        is_constant_shaped_operand(&operand).then(|| operand.clone())
    } else {
        None
    };
    if literal.is_none() && constant.is_none() {
        return None;
    }
    let request = ModuleRequest {
        parameters: vec![parameter.clone()],
        owner_start_line: owner.start_line,
        owner_end_line: owner.end_line,
        constant,
        changed_line: line,
        changed_text: line_text.to_string(),
    };
    let resolved = module_admits(owner, source, request)?;
    let value = match resolved {
        Some(value) => value,
        None => literal?,
    };
    Some(TypeScriptBoundaryInput {
        parameter,
        index,
        operand,
        value,
    })
}

/// [`ts_boundary_fact_for_change`] over an already-read module source, for
/// a comparison between two distinct owner parameters (#4759). The same
/// module rules hold for both: each is read-only, and the changed line runs
/// on every call.
pub(crate) fn ts_boundary_parameters_in_source(
    source: &str,
    line: usize,
    line_text: &str,
    owner: &TypeScriptOwner,
) -> Option<TypeScriptBoundaryParameters> {
    let ((parameter, index), (operand, operand_index)) = discriminator_sides(line_text, owner)?;
    let (index, operand_index) = (index?, operand_index?);
    if index == operand_index
        || !comparison_has_whole_sides(
            boundary_comparison_line(line_text, owner),
            &parameter,
            &operand,
        )
    {
        return None;
    }
    let request = ModuleRequest {
        parameters: vec![parameter.clone(), operand.clone()],
        owner_start_line: owner.start_line,
        owner_end_line: owner.end_line,
        constant: None,
        changed_line: line,
        changed_text: line_text.to_string(),
    };
    module_admits(owner, source, request)?;
    Some(TypeScriptBoundaryParameters {
        parameter,
        index,
        operand,
        operand_index,
    })
}

/// The evidence line for an edit that only puts a keyword in the place of one
/// strictly compared literal (`value === "a"` to `value === null`), where the
/// other side is a read-only owner parameter and `discriminator` is the missing
/// check. A call then tells the versions apart only through an argument equal
/// to one of the two values, so the projection can refuse any other. An edit
/// of the operator, or of anything else on the line, gives no fact.
pub(crate) fn ts_boundary_keyword_in_source(
    source: &str,
    line: usize,
    line_text: &str,
    old_line_text: &str,
    discriminator: &str,
    owner: &TypeScriptOwner,
) -> Option<String> {
    let (index, parameter, keyword) = keyword_comparison(discriminator, owner)?;
    let replaced = replaced_operand(old_line_text, line_text, parameter, keyword)?;
    // The tree under `--root` may not be the diff's post-image.
    if source.lines().nth(line.checked_sub(1)?)?.trim() != line_text.trim() {
        return None;
    }
    let request = ModuleRequest {
        parameters: vec![parameter.to_string()],
        owner_start_line: owner.start_line,
        owner_end_line: owner.end_line,
        constant: None,
        changed_line: line,
        changed_text: line_text.to_string(),
    };
    module_reads(owner, source, request, false)?;
    Some(format!(
        "{TYPESCRIPT_BOUNDARY_KEYWORD_PREFIX}parameter={parameter};index={index};operand={keyword};replaced={replaced}"
    ))
}

/// The parameter's position, its name and the keyword of `value == null`.
fn keyword_comparison<'d>(
    discriminator: &'d str,
    owner: &TypeScriptOwner,
) -> Option<(usize, &'d str, &'d str)> {
    let (left, right) = discriminator.split_once(" == ")?;
    let (left, right) = (left.trim(), right.trim());
    // `params` is recorded only for a fixed positional signature.
    owner.arity?;
    let (parameter, keyword) = match (is_keyword_value(left), is_keyword_value(right)) {
        (false, true) => (left, right),
        (true, false) => (right, left),
        _ => return None,
    };
    let index = owner.params.iter().position(|param| param == parameter)?;
    Some((index, parameter, keyword))
}

fn is_keyword_value(operand: &str) -> bool {
    matches!(operand, "null" | "undefined" | "true" | "false")
}

/// The literal that stood where `new` has `keyword`, when that is the only
/// difference between the lines and `parameter` is strictly compared with it.
fn replaced_operand<'o>(
    old: &'o str,
    new: &str,
    parameter: &str,
    keyword: &str,
) -> Option<&'o str> {
    let operators = ["===", "!=="];
    new.match_indices(keyword).find_map(|(at, _)| {
        let (before, after) = (&new[..at], &new[at + keyword.len()..]);
        // `true` in `true_value` is no keyword.
        if before.ends_with(is_name_char) || after.starts_with(is_name_char) {
            return None;
        }
        let replaced = old.strip_prefix(before)?.strip_suffix(after)?;
        let whole = |text: &str| {
            text.strip_suffix(parameter)
                .is_some_and(|rest| !rest.ends_with(|c: char| is_name_char(c) || c == '.'))
        };
        let compared = operators.iter().any(|operator| {
            before
                .trim_end()
                .strip_suffix(operator)
                .is_some_and(|rest| whole(rest.trim_end()))
                || after
                    .trim_start()
                    .strip_prefix(operator)
                    .and_then(|rest| rest.trim_start().strip_prefix(parameter))
                    .is_some_and(|rest| {
                        !rest.starts_with(|c: char| is_name_char(c) || matches!(c, '.' | '[' | '('))
                    })
        });
        (compared && is_primitive_literal(replaced)).then_some(replaced)
    })
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// One keyword value, plain integer or quoted text without an escape.
fn is_primitive_literal(text: &str) -> bool {
    let quoted = |quote: char| {
        text.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .is_some_and(|inner| !inner.contains([quote, '\\']))
    };
    is_keyword_value(text) || integer_literal(text).is_some() || quoted('"') || quoted('\'')
}

/// [`ts_boundary_keyword_in_source`], read from the owner's module through the
/// workspace root.
pub(crate) fn ts_boundary_keyword_for_change(
    line: usize,
    line_text: &str,
    old_line_text: &str,
    discriminator: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<String> {
    // Do not read the module for a comparison without a keyword.
    keyword_comparison(discriminator, owner)?;
    let source = super::bounded_read::normalize_crlf(super::read_source_text(
        &workspace_root?.join(&owner.file),
    )?);
    ts_boundary_keyword_in_source(
        &source,
        line,
        line_text,
        old_line_text,
        discriminator,
        owner,
    )
}

/// Run the module rules for `request` on the owner's module token stream.
/// `None` when any rule fails; otherwise the resolved constant value, if the
/// request names a constant.
fn module_admits(
    owner: &TypeScriptOwner,
    source: &str,
    request: ModuleRequest,
) -> Option<Option<i64>> {
    module_reads(owner, source, request, true)
}

/// [`module_admits`], where `every_call` also asks that the changed line runs
/// on every call. Without it, the request is for a keyword value, and a module
/// that binds the name `undefined` itself is refused.
fn module_reads(
    owner: &TypeScriptOwner,
    source: &str,
    request: ModuleRequest,
    every_call: bool,
) -> Option<Option<i64>> {
    let file = owner.file.clone();
    let owned_source = source.to_string();
    parse_on_worker(&file, &owned_source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file))
            .with_config(TokensParserConfig)
            .parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        if !every_call && binds_undefined(&ret.program) {
            return None;
        }
        let tokens: Vec<Tok> = ret
            .tokens
            .iter()
            .map(|token| Tok {
                kind: token.kind(),
                start: token.start() as usize,
                end: token.end() as usize,
                escaped: token.escaped(),
            })
            .collect();
        let constant = match &request.constant {
            Some(name) => Some(resolve_module_constant(
                &ret.program.body,
                source,
                &tokens,
                name,
            )?),
            None => None,
        };
        (request
            .parameters
            .iter()
            .all(|parameter| parameter_is_read_only(source, &tokens, &request, parameter))
            && (!every_call || changed_line_runs_on_every_call(source, &tokens, &request)))
        .then_some(constant)
    })
    .ok()?
}

/// Whether the module gives the name `undefined` to a value of its own, as in
/// `function f(value, undefined)`.
fn binds_undefined(program: &oxc_ast::ast::Program<'_>) -> bool {
    struct Bindings(bool);
    impl<'a> Visit<'a> for Bindings {
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.0 |= id.name == "undefined";
        }
    }
    let mut bindings = Bindings(false);
    bindings.visit_program(program);
    bindings.0
}

/// Line-level punctuators, longest first, for [`comparison_has_whole_sides`].
const LINE_PUNCTUATORS: &[&str] = &[
    ">>>=", "===", "!==", ">>>", "**=", "<<=", ">>=", "&&=", "||=", "??=", "&&", "||", "??", "?.",
    "=>", ">=", "<=", "==", "!=", ">>", "<<", "++", "--", "**", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=",
];

/// Split a changed line into identifier/number words and punctuators.
/// Whitespace is dropped; `.` stays its own punctuator so a member read
/// (`order.amount`) never passes for the bare parameter. A unary minus before
/// an unsigned integer (`n < -1`) is kept on the literal token.
fn line_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut rest = line;
    while let Some(ch) = rest.chars().next() {
        if ch.is_whitespace() {
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let word_len = rest
            .char_indices()
            .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_' || *ch == '$'))
            .map_or(rest.len(), |(at, _)| at);
        let len = if word_len > 0 {
            word_len
        } else {
            LINE_PUNCTUATORS
                .iter()
                .find(|punct| rest.starts_with(**punct))
                .map_or(ch.len_utf8(), |punct| punct.len())
        };
        tokens.push(rest[..len].to_string());
        rest = &rest[len..];
    }
    merge_unary_minus_integer_tokens(&mut tokens);
    tokens
}

fn is_unsigned_decimal_token(token: &str) -> bool {
    !token.is_empty()
        && token.starts_with(|ch: char| ch.is_ascii_digit())
        && token.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
}

/// Whether `tokens[minus_at] == "-"` is a sign on the following digits, not
/// subtraction from the previous token (`amount - OFFSET`).
fn unary_minus_may_prefix(tokens: &[String], minus_at: usize) -> bool {
    if minus_at == 0 {
        return true;
    }
    const UNARY_MINUS_AFTER: &[&str] = &[
        "(", ",", "?", ":", ";", "{", "[", "return", "&&", "||", "??", "===", "!==", "==", "!=",
        ">=", "<=", ">", "<", "+", "*", "/", "%", "=", "=>", "!", "~",
    ];
    UNARY_MINUS_AFTER.contains(&tokens[minus_at - 1].as_str())
}

fn merge_unary_minus_integer_tokens(tokens: &mut Vec<String>) {
    let mut merged = Vec::with_capacity(tokens.len());
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index] == "-"
            && index + 1 < tokens.len()
            && is_unsigned_decimal_token(&tokens[index + 1])
            && unary_minus_may_prefix(tokens, index)
        {
            merged.push(format!("-{}", tokens[index + 1]));
            index += 2;
        } else {
            merged.push(tokens[index].clone());
            index += 1;
        }
    }
    *tokens = merged;
}

/// Whether the changed line compares `parameter` and `operand` as the whole
/// operands of one relational or equality operator. Arithmetic, a member
/// access, or a chained comparison on either side (`OFFSET + amount >= LIMIT`,
/// `amount >= LIMIT + 1`, `2 * amount > LIMIT`) moves the real boundary away
/// from the operand's value, so the derivation fails closed. So does a side at
/// the start or end of the line, since the expression may continue across a
/// line break.
pub(super) fn comparison_has_whole_sides(line: &str, parameter: &str, operand: &str) -> bool {
    const COMPARISONS: &[&str] = &["===", "!==", "==", "!=", ">=", "<=", ">", "<"];
    const BEFORE: &[&str] = &[
        "(", "&&", "||", "?", ":", ",", "=", "=>", "return", "{", ";",
    ];
    const AFTER: &[&str] = &[")", "&&", "||", "?", ":", ";", ",", "}"];
    // The line tokenizer does not know literal or comment spans, so a string,
    // template, regular expression, or comment could carry a look-alike
    // comparison (`"over: amount >= LIMIT"`). Refuse any line that has one.
    if line.contains(['"', '\'', '`']) || !slashes_are_plain_division(line) {
        return false;
    }
    let tokens = line_tokens(line);
    // A second comparison on the line may be the one the diff changed, and
    // the discriminator extraction cannot tell which one it paired.
    if tokens
        .iter()
        .filter(|token| COMPARISONS.contains(&token.as_str()))
        .count()
        != 1
    {
        return false;
    }
    let mut found = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        if !COMPARISONS.contains(&token.as_str()) || at == 0 {
            continue;
        }
        let (Some(left), Some(right)) = (tokens.get(at - 1), tokens.get(at + 1)) else {
            continue;
        };
        let pair =
            (left == parameter && right == operand) || (left == operand && right == parameter);
        if !pair {
            continue;
        }
        // Both edges must be visible on the changed line: a side that starts
        // or ends the line may continue on a neighbouring line
        // (`if (amount >= LIMIT` / `+ 1) {`), which this line cannot show.
        let before_ok = at >= 2 && BEFORE.contains(&tokens[at - 2].as_str());
        let after_ok = tokens
            .get(at + 2)
            .is_some_and(|next| AFTER.contains(&next.as_str()));
        if !(before_ok && after_ok) {
            return false;
        }
        // The comparison must open the line's statement: anything else before
        // it (`ok || `, `c ? x : `, `if (skip) return 0;`, `else if (`, a
        // method or callback body) may skip evaluating it.
        let prefix: Vec<&str> = tokens[..at - 1].iter().map(String::as_str).collect();
        if !statement_opens_with_comparison(&prefix) {
            return false;
        }
        found += 1;
    }
    found == 1
}

/// Whether every `/` on the line is a plain division: it follows an
/// identifier, number, `)` or `]` (never a keyword such as `return`), and the
/// line has no `//` or `/*` comment opener. A regular expression literal can
/// only start where a value is expected, so a `/` in division position cannot
/// open one; any other `/` keeps the line refused (#11628).
fn slashes_are_plain_division(line: &str) -> bool {
    if line.contains("//") || line.contains("/*") {
        return false;
    }
    const VALUE_KEYWORDS: &[&str] = &[
        "return",
        "typeof",
        "case",
        "do",
        "else",
        "in",
        "instanceof",
        "of",
        "void",
        "delete",
        "throw",
        "new",
        "yield",
        "await",
    ];
    line.char_indices()
        .filter(|(_, ch)| *ch == '/')
        .all(|(at, _)| {
            let before = line[..at].trim_end();
            match before.chars().next_back() {
                Some(')' | ']') => true,
                Some(ch) if ch.is_alphanumeric() || ch == '_' || ch == '$' => {
                    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
                    // `rfind` yields the separator's start byte; step over its
                    // whole UTF-8 width so a multibyte separator (`€`, `…`)
                    // cannot split a character.
                    let word_start = before
                        .char_indices()
                        .rev()
                        .find(|(_, c)| !is_word(*c))
                        .map_or(0, |(i, c)| i + c.len_utf8());
                    !VALUE_KEYWORDS.contains(&&before[word_start..])
                }
                _ => false,
            }
        })
}

/// Whether `prefix`, the line tokens before a comparison's first side, is
/// one of the statement openings that always evaluate it: `if (`, `return`,
/// or `const|let|var NAME =`.
fn statement_opens_with_comparison(prefix: &[&str]) -> bool {
    let is_name = |word: &str| {
        word.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_' || ch == '$')
            && word
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
    };
    match prefix {
        ["if", "("] | ["return"] => true,
        [declare, name, "="] => matches!(*declare, "const" | "let" | "var") && is_name(name),
        _ => false,
    }
}

struct ModuleRequest {
    /// The owner parameters the changed comparison reads.
    parameters: Vec<String>,
    owner_start_line: usize,
    owner_end_line: usize,
    constant: Option<String>,
    /// 1-based line of the changed comparison in the owner's module.
    changed_line: usize,
    /// The diff's text for that line.
    changed_text: String,
}

#[derive(Clone, Copy)]
pub(super) struct Tok {
    pub(super) kind: Kind,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) escaped: bool,
}

impl Tok {
    pub(super) fn text<'s>(&self, source: &'s str) -> &'s str {
        source.get(self.start..self.end).unwrap_or("")
    }
}

/// A plain decimal integer literal (`100`, `10_000`, `-1`, `-0`) as `i64`.
/// Floats, exponents, bigints, radix prefixes, unary `+`, and spaced signs
/// (`- 1`) are refused.
pub(super) fn integer_literal(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('+') {
        return None;
    }
    let unsigned = raw.strip_prefix('-').unwrap_or(raw);
    if unsigned.is_empty()
        || !unsigned.starts_with(|ch: char| ch.is_ascii_digit())
        || !unsigned.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
        || unsigned.ends_with('_')
        || unsigned.contains("__")
        || (unsigned.len() > 1 && unsigned.starts_with('0'))
    {
        return None;
    }
    raw.replace('_', "").parse::<i64>().ok()
}

/// The value of `name` in the module text `source` of `file` when it binds the
/// name exactly once, at the top level, with an immutable
/// `const NAME = <integer literal>` and every other occurrence is a plain
/// read (#10707, #10706). The test file's own module-level constants resolve
/// through this same rule the owner's module constants do. `None` for any
/// parse error, other kind of binding, or value outside the safe-integer
/// range.
pub(super) fn ts_module_integer_constant(file: &Path, source: &str, name: &str) -> Option<i64> {
    let name = name.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file))
            .with_config(TokensParserConfig)
            .parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        let tokens: Vec<Tok> = ret
            .tokens
            .iter()
            .map(|token| Tok {
                kind: token.kind(),
                start: token.start() as usize,
                end: token.end() as usize,
                escaped: token.escaped(),
            })
            .collect();
        resolve_module_constant(&ret.program.body, source, &tokens, &name)
            .filter(|value| is_safe_number_integer(*value))
    })
    .ok()?
}

/// The value of `name` when the module binds it exactly once, at the top
/// level, with an immutable `const NAME = <integer literal>`, and every other
/// occurrence is a plain read. `None` otherwise.
fn resolve_module_constant(
    body: &[Statement<'_>],
    source: &str,
    tokens: &[Tok],
    name: &str,
) -> Option<i64> {
    resolve_module_constant_folding(body, source, tokens, name, None)
}

/// Longest chain of module constants one fold follows (`const h = m * 60`,
/// `const m = s * 60`, ...). A longer or cyclic chain fails closed.
const FOLD_DEPTH: u8 = 8;

/// [`resolve_module_constant`] that, when `fold` is `Some(depth)`, also
/// accepts an initializer built only from decimal integer literals, other
/// module constants that resolve under these same rules, parentheses and the
/// `*`, `+`, `-` operators (#15358). Every intermediate and the final value
/// must be a non-negative safe integer, so an overflow, a negative result or
/// any other operator, call, member read, cast or non-integer literal
/// refuses.
fn resolve_module_constant_folding(
    body: &[Statement<'_>],
    source: &str,
    tokens: &[Tok],
    name: &str,
    fold: Option<u8>,
) -> Option<i64> {
    if module_is_opaque(source, tokens) {
        return None;
    }
    let mut declaration: Option<(usize, i64)> = None;
    let mut allowed_reads: Vec<usize> = Vec::new();
    for statement in body {
        let declaration_of = |decl: &VariableDeclaration<'_>| -> Option<Option<(usize, i64)>> {
            let declarator = decl.declarations.iter().find(|declarator| {
                matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == name)
            })?;
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return Some(None);
            };
            if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const || decl.declare {
                return Some(None);
            }
            let value = declarator
                .init
                .as_ref()
                .and_then(|init| fold_initializer(init, body, source, tokens, fold));
            Some(value.map(|value| (id.span.start as usize, value)))
        };
        let found = match statement {
            Statement::VariableDeclaration(decl) => declaration_of(decl),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(decl)) => declaration_of(decl),
                _ => {
                    // `export { NAME }` / `export { NAME as OTHER }` without a
                    // source re-exports the local binding: a read.
                    if export.source.is_none() {
                        for specifier in &export.specifiers {
                            if let ModuleExportName::IdentifierReference(local) = &specifier.local
                                && local.name == name
                            {
                                allowed_reads.push(local.span.start as usize);
                            }
                        }
                    }
                    None
                }
            },
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::Identifier(ident) = &export.declaration
                    && ident.name == name
                {
                    allowed_reads.push(ident.span.start as usize);
                }
                None
            }
            _ => None,
        };
        match found {
            // A top-level binding of the name that is not a single
            // immutable integer `const`.
            // A second declaration of the same name is ambiguous.
            Some(Some(_)) if declaration.is_some() => return None,
            Some(None) => return None,
            Some(Some(found)) => declaration = Some(found),
            None => {}
        }
    }
    let (declaration_at, value) = declaration?;
    for (at, token) in tokens.iter().enumerate() {
        if !token.kind.is_identifier_name() || token.text(source) != name {
            continue;
        }
        if token.start == declaration_at || allowed_reads.contains(&token.start) {
            continue;
        }
        if !occurrence_is_plain_read(source, tokens, at) {
            return None;
        }
    }
    Some(value)
}

/// The value of a constant initializer: a decimal integer literal, or (only
/// when `fold` is `Some`) literals, module constants and `*`/`+`/`-` joined by
/// parentheses, every step a non-negative safe integer.
fn fold_initializer(
    expression: &Expression<'_>,
    body: &[Statement<'_>],
    source: &str,
    tokens: &[Tok],
    fold: Option<u8>,
) -> Option<i64> {
    if let Expression::NumericLiteral(literal) = expression {
        let value = literal
            .raw
            .as_ref()
            .and_then(|raw| integer_literal(raw.as_str()))?;
        return (fold.is_none() || is_safe_number_integer(value)).then_some(value);
    }
    let depth = fold?;
    let value = match expression {
        Expression::ParenthesizedExpression(inner) => {
            fold_initializer(&inner.expression, body, source, tokens, fold)?
        }
        Expression::Identifier(reference) => {
            let remaining = depth.checked_sub(1)?;
            resolve_module_constant_folding(
                body,
                source,
                tokens,
                reference.name.as_str(),
                Some(remaining),
            )?
        }
        Expression::BinaryExpression(binary) => {
            let left = fold_initializer(&binary.left, body, source, tokens, fold)?;
            let right = fold_initializer(&binary.right, body, source, tokens, fold)?;
            match binary.operator {
                oxc_ast::ast::BinaryOperator::Multiplication => left.checked_mul(right)?,
                oxc_ast::ast::BinaryOperator::Addition => left.checked_add(right)?,
                oxc_ast::ast::BinaryOperator::Subtraction => left.checked_sub(right)?,
                _ => return None,
            }
        }
        _ => return None,
    };
    (value >= 0 && is_safe_number_integer(value)).then_some(value)
}

/// The value of `name` in the module text `source` of `file` when it is a
/// single immutable module `const` whose initializer folds from literals and
/// other such constants (#15358): the [`ts_module_integer_constant`] rules
/// plus `*`, `+`, `-` and parentheses. `None` for anything else.
pub(super) fn ts_module_folded_integer_constant(
    file: &Path,
    source: &str,
    name: &str,
) -> Option<i64> {
    let name = name.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file))
            .with_config(TokensParserConfig)
            .parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        let tokens: Vec<Tok> = ret
            .tokens
            .iter()
            .map(|token| Tok {
                kind: token.kind(),
                start: token.start() as usize,
                end: token.end() as usize,
                escaped: token.escaped(),
            })
            .collect();
        resolve_module_constant_folding(&ret.program.body, source, &tokens, &name, Some(FOLD_DEPTH))
    })
    .ok()?
}

/// `eval`, `with`, or an escaped identifier anywhere in the module can bind
/// or spell a name the token rules do not see.
pub(super) fn module_is_opaque(source: &str, tokens: &[Tok]) -> bool {
    tokens.iter().any(|token| {
        token.kind == Kind::With
            || (token.kind.is_identifier_name() && (token.escaped || token.text(source) == "eval"))
    })
}

/// `true` when the owner reads `parameter` only: exactly one occurrence in
/// the signature's parameter list, none before it, and every later one a
/// plain read (no write, update, redeclaration, or nested binding of the
/// same name). `arguments`, `eval`, and `with` in the module fail closed.
fn parameter_is_read_only(
    source: &str,
    tokens: &[Tok],
    request: &ModuleRequest,
    parameter: &str,
) -> bool {
    if module_is_opaque(source, tokens) {
        return false;
    }
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let Some(&span_start) = line_starts.get(request.owner_start_line.saturating_sub(1)) else {
        return false;
    };
    let span_end = line_starts
        .get(request.owner_end_line)
        .copied()
        .unwrap_or(source.len());
    let owner_tokens: Vec<usize> = (0..tokens.len())
        .filter(|&at| tokens[at].start >= span_start && tokens[at].end <= span_end)
        .collect();
    if owner_tokens
        .iter()
        .any(|&at| tokens[at].kind.is_identifier_name() && tokens[at].text(source) == "arguments")
    {
        return false;
    }
    let Some(&open) = owner_tokens
        .iter()
        .find(|&&at| tokens[at].kind == Kind::LParen)
    else {
        return false;
    };
    let Some(close) = matching_close(tokens, open) else {
        return false;
    };
    let changed_line_start = line_starts
        .get(request.changed_line.saturating_sub(1))
        .copied()
        .unwrap_or(span_end);
    let changed_line_end = line_starts
        .get(request.changed_line)
        .copied()
        .unwrap_or(source.len());
    // In such a scope the name means something else, and the changed line is
    // outside of it.
    let inner_scopes: Vec<std::ops::Range<usize>> = owner_tokens
        .iter()
        .filter(|&&at| {
            at > close
                && tokens[at].kind.is_identifier_name()
                && tokens[at].text(source) == parameter
        })
        .filter_map(|&at| inner_block_scope(tokens, at))
        .filter(|scope| scope.end <= changed_line_start || scope.start >= changed_line_end)
        .collect();
    let mut in_signature = 0usize;
    for &at in &owner_tokens {
        let token = &tokens[at];
        if !token.kind.is_identifier_name() || token.text(source) != parameter {
            continue;
        }
        if matches!(
            at.checked_sub(1).map(|prev| tokens[prev].kind),
            Some(Kind::Dot | Kind::QuestionDot)
        ) {
            // `obj.amount` names a property, not the parameter.
            continue;
        }
        if at < open {
            return false;
        }
        if at < close {
            in_signature += 1;
            continue;
        }
        if inner_scopes
            .iter()
            .any(|scope| scope.contains(&token.start))
        {
            continue;
        }
        if !occurrence_is_plain_read(source, tokens, at) {
            return false;
        }
    }
    in_signature == 1
}

/// The text in which the `const` or `let` name at `at` hides an outer one: the
/// block that declares it, or the whole `for (const name of ...) { ... }`. Any
/// other binding form, and a loop without a block, is `None`.
fn inner_block_scope(tokens: &[Tok], at: usize) -> Option<std::ops::Range<usize>> {
    let keyword = at.checked_sub(1)?;
    // `'x' as const` or `o.const`, then a line that starts with the name,
    // declares nothing.
    if !matches!(tokens[keyword].kind, Kind::Const | Kind::Let)
        || matches!(
            tokens[keyword.checked_sub(1)?].kind,
            Kind::As | Kind::Dot | Kind::QuestionDot
        )
    {
        return None;
    }
    let open = enclosing_open(tokens, at)?;
    match tokens[open].kind {
        Kind::LCurly => Some(tokens[open].start..tokens[matching_close(tokens, open)?].end),
        Kind::LParen => {
            let before = open.checked_sub(1)?;
            let head = match tokens[before].kind {
                Kind::Await => before.checked_sub(1)?,
                _ => before,
            };
            let body = matching_close(tokens, open)? + 1;
            (tokens[head].kind == Kind::For && tokens.get(body)?.kind == Kind::LCurly)
                .then_some(tokens[head].start..tokens[matching_close(tokens, body)?].end)
        }
        _ => None,
    }
}

/// Whether every call of the owner evaluates the changed line: the line
/// lies inside the owner, after the signature, at the top level
/// of a block body, and no earlier body token can leave the function or
/// skip the line (`return`, `throw`, `break`, `continue`, `yield`, a loop
/// or `await` that may not finish, or an enclosing
/// `if`/loop/`switch`/`try`/callback block). An early guard such
/// as `if (amount === 5000) return 0;` would stop the derived input before
/// the changed comparison, so it fails closed. Expression-bodied and curried
/// arrows, returned functions, and generators are not admitted.
/// Line text used for whole-side comparison gates on a changed owner line.
fn boundary_comparison_line<'a>(line_text: &'a str, owner: &TypeScriptOwner) -> &'a str {
    if owner.start_line == owner.end_line {
        one_line_function_first_statement(line_text)
    } else {
        line_text
    }
}

fn changed_line_runs_on_every_call(source: &str, tokens: &[Tok], request: &ModuleRequest) -> bool {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let changed = request.changed_line;
    let one_line_owner = request.owner_start_line == request.owner_end_line;
    if changed > request.owner_end_line {
        return false;
    }
    if one_line_owner {
        if changed != request.owner_start_line {
            return false;
        }
    } else if changed <= request.owner_start_line {
        return false;
    }
    let Some(&line_start) = line_starts.get(changed - 1) else {
        return false;
    };
    let Some(&span_start) = line_starts.get(request.owner_start_line.saturating_sub(1)) else {
        return false;
    };
    let Some(open) = (0..tokens.len())
        .find(|&at| tokens[at].start >= span_start && tokens[at].kind == Kind::LParen)
    else {
        return false;
    };
    let Some(close) = matching_close(tokens, open) else {
        return false;
    };
    if !one_line_owner && tokens[close].end > line_start {
        return false;
    }
    // The changed line must start a fresh statement: the previous token ends
    // one (`;`, a closed block, or the body's `{`) and the line itself opens
    // with a statement keyword. A braceless `if`/loop body, an `else`
    // branch, or an expression continued from the previous line (`? :`,
    // `&&`, `=>`) would otherwise pass with a balanced stack.
    let line_end = line_starts.get(changed).copied().unwrap_or(source.len());
    // The module's own line must equal the diff's changed line, which also
    // refuses a line inside a block comment. The reach rules below read the
    // tree at `--root` and assume it is the diff's post-image; a tree that
    // differs elsewhere but coincides on this line is outside the claim.
    let source_line = source.get(line_start..line_end).unwrap_or("");
    if source_line.trim() != request.changed_text.trim() {
        return false;
    }
    // Generators run no body code until iterated.
    if tokens[..open]
        .iter()
        .any(|token| token.start >= span_start && token.kind == Kind::Star)
    {
        return false;
    }
    // Between the parameter list and the body `{` only a plain return type
    // and the owner's own `=>` may appear; a curried arrow (`=> () => {`) or
    // a returned `function` body is not the owner's body.
    let Some(body_open) = (close + 1..tokens.len()).find(|&at| tokens[at].kind == Kind::LCurly)
    else {
        return false;
    };
    let head = &tokens[close + 1..body_open];
    let plain_head = head.iter().enumerate().all(|(at, token)| match token.kind {
        Kind::Arrow => at + 1 == head.len(),
        Kind::Colon
        | Kind::Dot
        | Kind::LAngle
        | Kind::RAngle
        | Kind::LBrack
        | Kind::RBrack
        | Kind::Pipe
        | Kind::Amp
        | Kind::Comma
        | Kind::Question => true,
        kind => kind.is_identifier_name() && kind != Kind::Function && kind != Kind::Async,
    });
    // The chosen `{` must enclose the changed line: a type literal in the
    // return type (`: { (): number } => () => {`) closes before it.
    let encloses_line = matching_close(tokens, body_open).is_some_and(|end| {
        if one_line_owner {
            tokens[end].start >= line_start
        } else {
            tokens[end].start >= line_end
        }
    });
    if !plain_head || !encloses_line {
        return false;
    }
    let body = &tokens[close + 1..];
    let before_line = if one_line_owner {
        let Some(at) = body.iter().position(|token| {
            token.start >= line_start
                && matches!(
                    token.kind,
                    Kind::If | Kind::Return | Kind::Const | Kind::Let | Kind::Var
                )
        }) else {
            return false;
        };
        at
    } else {
        body.iter()
            .take_while(|token| token.start < line_start)
            .count()
    };
    let starts_statement = body.get(before_line).is_some_and(|first| {
        first.start < line_end
            && matches!(
                first.kind,
                Kind::If | Kind::Return | Kind::Const | Kind::Let | Kind::Var
            )
    });
    let follows_statement = before_line
        .checked_sub(1)
        .and_then(|last| body.get(last))
        .is_some_and(|last| matches!(last.kind, Kind::Semicolon | Kind::LCurly | Kind::RCurly));
    if !(starts_statement && follows_statement) {
        return false;
    }
    let mut open_groups: Vec<Kind> = Vec::new();
    for token in &body[..before_line] {
        match token.kind {
            // An earlier exit, or a loop or `await` that may not finish for
            // the boundary input, can keep the changed line from running.
            Kind::Return
            | Kind::Throw
            | Kind::Break
            | Kind::Continue
            | Kind::Yield
            | Kind::While
            | Kind::Do
            | Kind::For
            | Kind::Await => {
                return false;
            }
            Kind::LParen | Kind::LBrack | Kind::LCurly | Kind::TemplateHead => {
                open_groups.push(token.kind);
            }
            Kind::RParen | Kind::RBrack | Kind::RCurly | Kind::TemplateTail
                if open_groups.pop().is_none() =>
            {
                return false;
            }
            _ => {}
        }
    }
    open_groups == [Kind::LCurly]
}

/// Index of the token closing the group opened at `open`.
fn matching_close(tokens: &[Tok], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            Kind::LParen | Kind::LBrack | Kind::LCurly | Kind::TemplateHead => depth += 1,
            Kind::RParen | Kind::RBrack | Kind::RCurly | Kind::TemplateTail => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Index of the token opening the innermost group around `at`.
fn enclosing_open(tokens: &[Tok], at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..at).rev() {
        match tokens[index].kind {
            Kind::RParen | Kind::RBrack | Kind::RCurly => depth += 1,
            Kind::LParen | Kind::LBrack | Kind::LCurly => {
                if depth == 0 {
                    return Some(index);
                }
                depth -= 1;
            }
            // Template parts interleave with braces; refuse to guess.
            Kind::TemplateHead | Kind::TemplateMiddle | Kind::TemplateTail => return None,
            _ => {}
        }
    }
    None
}

/// Whether the identifier token at `at` is a plain read of its binding.
///
/// Positive recognition only: the previous token must put the name in
/// expression position (an operator, `return`, `typeof`, an arrow body, a
/// template substitution, ...) and the next token must not assign, update,
/// or open an arrow body. A name after `(`, `[`, or `,` counts only when a
/// binary operator follows (no parameter, destructuring, or catch pattern
/// can continue that way) or when it is a whole argument of a call.
/// Everything else — declarations, parameters, patterns, object keys, labels,
/// type positions after `:` — fails closed.
pub(super) fn occurrence_is_plain_read(source: &str, tokens: &[Tok], at: usize) -> bool {
    let kind_at = |index: Option<usize>| index.and_then(|i| tokens.get(i)).map(|token| token.kind);
    let prev = kind_at(at.checked_sub(1));
    let next = kind_at(Some(at + 1));
    // Any write or arrow parameter fails closed — including a same-named
    // member write (`exports.NAME = 5`, `this.NAME += 1`), which cannot
    // rebind a module `const` but is not worth reasoning about.
    if next.is_some_and(|kind| is_assignment(kind) || matches!(kind, Kind::Arrow))
        || matches!(prev, Some(Kind::Plus2 | Kind::Minus2))
        || matches!(next, Some(Kind::Plus2 | Kind::Minus2))
    {
        return false;
    }
    if matches!(prev, Some(Kind::Dot | Kind::QuestionDot)) {
        // A member name (`obj.NAME`) read is not an occurrence of the binding.
        return true;
    }
    let Some(prev) = prev else {
        return false;
    };
    match prev {
        Kind::Star => {
            // `a * NAME` and `yield* NAME` read; `function* NAME` and a
            // generator method `*NAME()` bind.
            matches!(
                kind_at(at.checked_sub(2)),
                Some(
                    Kind::Ident
                        | Kind::RParen
                        | Kind::RBrack
                        | Kind::Yield
                        | Kind::Decimal
                        | Kind::Float
                )
            )
        }
        Kind::Default => kind_at(at.checked_sub(2)) == Some(Kind::Export),
        Kind::LParen | Kind::LBrack | Kind::Comma => {
            next.is_some_and(continues_expression)
                || (matches!(next, Some(Kind::RParen | Kind::Comma))
                    && is_call_argument(source, tokens, at))
        }
        kind if is_read_position_operator(kind) => true,
        Kind::Return
        | Kind::Typeof
        | Kind::Await
        | Kind::Throw
        | Kind::Case
        | Kind::Yield
        | Kind::Void
        | Kind::In
        | Kind::Of
        | Kind::New
        | Kind::Delete
        | Kind::Instanceof
        | Kind::Extends
        | Kind::TemplateHead
        | Kind::TemplateMiddle => true,
        _ => false,
    }
}

/// A whole call argument: the enclosing group is `(` directly after a callee
/// (an identifier that is not a declaration name, or a call/index result),
/// and its close is not followed by a function body, arrow, or return type.
fn is_call_argument(source: &str, tokens: &[Tok], at: usize) -> bool {
    let Some(open) = enclosing_open(tokens, at) else {
        return false;
    };
    if tokens[open].kind != Kind::LParen {
        return false;
    }
    let Some(callee) = open.checked_sub(1).map(|index| tokens[index]) else {
        return false;
    };
    let callee_ok = match callee.kind {
        // `pick((NAME))`: a group that is itself a whole argument of a call
        // only groups its name. Nothing binds inside a parenthesized
        // argument, and the outer group must still pass this same check.
        Kind::LParen | Kind::Comma => {
            return matching_close(tokens, open).is_some_and(|close| {
                matches!(
                    tokens.get(close + 1).map(|token| token.kind),
                    Some(Kind::RParen | Kind::Comma)
                )
            }) && is_call_argument(source, tokens, open);
        }
        // `pick<number>(NAME)` (#18650): the type-argument list closes on
        // `>` (or `>>` / `>>>` when lists nest). Nothing declares through
        // `> (`, and in `a > (NAME)` the name is a read either way.
        Kind::RParen | Kind::RBrack | Kind::RAngle | Kind::ShiftRight | Kind::ShiftRight3 => true,
        Kind::Ident => {
            // `function name(...)`, `get name(...)`, `async name(...)`, and a
            // generator `*name(...)` declare, they do not call.
            !matches!(
                open.checked_sub(2).map(|index| tokens[index].kind),
                Some(
                    Kind::Function
                        | Kind::Get
                        | Kind::Set
                        | Kind::Async
                        | Kind::Star
                        | Kind::Static
                )
            ) && callee.text(source) != "function"
        }
        _ => false,
    };
    if !callee_ok {
        return false;
    }
    let Some(close) = matching_close(tokens, open) else {
        return false;
    };
    !matches!(
        tokens.get(close + 1).map(|token| token.kind),
        Some(Kind::LCurly | Kind::Arrow | Kind::Colon)
    )
}

fn is_assignment(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Eq
            | Kind::PlusEq
            | Kind::MinusEq
            | Kind::StarEq
            | Kind::Star2Eq
            | Kind::SlashEq
            | Kind::PercentEq
            | Kind::AmpEq
            | Kind::Amp2Eq
            | Kind::PipeEq
            | Kind::Pipe2Eq
            | Kind::CaretEq
            | Kind::ShiftLeftEq
            | Kind::ShiftRightEq
            | Kind::ShiftRight3Eq
            | Kind::Question2Eq
    )
}

/// Operators after which the next token is an expression operand.
fn is_read_position_operator(kind: Kind) -> bool {
    is_assignment(kind)
        || matches!(
            kind,
            Kind::Amp
                | Kind::Amp2
                | Kind::Bang
                | Kind::Caret
                | Kind::Eq2
                | Kind::Eq3
                | Kind::GtEq
                | Kind::LtEq
                | Kind::LAngle
                | Kind::RAngle
                | Kind::Minus
                | Kind::Neq
                | Kind::Neq2
                | Kind::Percent
                | Kind::Pipe
                | Kind::Pipe2
                | Kind::Plus
                | Kind::Question
                | Kind::Question2
                | Kind::ShiftLeft
                | Kind::ShiftRight
                | Kind::ShiftRight3
                | Kind::Slash
                | Kind::Star2
                | Kind::Tilde
                | Kind::Arrow
        )
}

/// Tokens that can only continue an expression after an operand — never a
/// parameter, destructuring pattern, or catch binding. `in` is excluded:
/// `for (NAME in obj)` assigns the name.
pub(super) fn continues_expression(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Amp
            | Kind::Amp2
            | Kind::Caret
            | Kind::Eq2
            | Kind::Eq3
            | Kind::GtEq
            | Kind::LtEq
            | Kind::LAngle
            | Kind::RAngle
            | Kind::Minus
            | Kind::Neq
            | Kind::Neq2
            | Kind::Percent
            | Kind::Pipe
            | Kind::Pipe2
            | Kind::Plus
            | Kind::Question2
            | Kind::ShiftLeft
            | Kind::ShiftRight
            | Kind::ShiftRight3
            | Kind::Slash
            | Kind::Star
            | Kind::Star2
            | Kind::Instanceof
            | Kind::Dot
            | Kind::QuestionDot
    )
}
