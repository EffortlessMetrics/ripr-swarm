//! Class-attribute string constant pin evidence for the Python preview
//! adapter (#15294).
//!
//! A changed class-body `name = "old text"` -> `name = "new text"` is a value
//! the class carries to whatever reads it later (a message formatted into an
//! exception, a label rendered into output). Tests that only construct the
//! class and compare an unrelated return value reach the owner without ever
//! observing the text, so a strong oracle on any such test must not read as
//! discrimination of the edit.
//!
//! The change is discriminated only when a related test's assertion carries a
//! plain string literal that the OLD text accepts and the NEW text rejects
//! (`pytest.raises(E, match="...")` naming the old message, or an equality on
//! the formatted message). `{placeholders}` in the text are wildcards. A
//! literal that fits both texts (an unchanged prefix) pins neither, and a
//! literal with regex syntax or an f-string brace is unreadable; neither
//! credits the edit. The gate engages only on a message-only edit of a
//! string-literal assignment directly owned by a class; every other shape
//! keeps the existing verdict.

use super::PythonOwner;
use super::related_tests::PythonRelatedCandidate;
use super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Why a class-attribute text edit is not discriminated.
pub(super) struct ClassAttrPinGap {
    pub(super) discriminator: String,
    pub(super) reason: String,
    /// The repair sentence that follows the reason.
    pub(super) next_step: String,
}

pub(super) fn python_class_attr_pin_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<ClassAttrPinGap> {
    let (name, new_text) = assigned_string(line_text)?;
    let (old_name, old_text) = assigned_string(old_line_text?)?;
    if name != old_name || old_text == new_text {
        return None;
    }
    let lines: Vec<&str> = owner_source?.lines().collect();
    let start = owner.start_line.checked_sub(1)?;
    let changed = line.checked_sub(1)?;
    if !lines.get(start)?.trim_start().starts_with("class ")
        || changed <= start
        || changed >= owner.end_line.min(lines.len())
    {
        return None;
    }
    let old = tokens(&old_text);
    let new = tokens(&new_text);
    // #15646: a literal pins only through an operand tied to the changed
    // attribute, the owner class or an error the test catches. The first
    // matching literal on any other operand is kept for the reason.
    let mut untied: Option<String> = None;
    let pinned = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            let ties = OperandTies::new(&candidate.test.body_text, &name, &owner.name);
            candidate.test.assertions.iter().any(|assertion| {
                pinning_literals(&assertion.text, &assertion.gate_text)
                    .into_iter()
                    .any(|pin| {
                        let literal: Vec<char> = pin.text.chars().collect();
                        // The old text must fit with the half-fixed rule; the
                        // new text only needs one fixed character (none when
                        // it is all placeholders), so a placeholder-heavy new
                        // text that could still produce the literal does not
                        // read as rejecting it.
                        // A short literal is ambiguous as a fragment, but
                        // whole-text equality with it is exact.
                        let tells_apart = (literal.len() >= 4
                            || (pin.whole && !literal.is_empty()))
                            && text_matches(&old, &literal, &pin, true)
                            && !text_matches(&new, &literal, &pin, false);
                        match &pin.operand {
                            _ if !tells_apart => false,
                            Some(operand) if !ties.expr_is_tied(operand) => {
                                untied.get_or_insert_with(|| pin.operand_text.clone());
                                false
                            }
                            _ => true,
                        }
                    })
            })
        });
    if pinned {
        return None;
    }
    if let Some(operand) = untied {
        return Some(ClassAttrPinGap {
            discriminator: format!("class attribute `{name}` text {new_text:?}"),
            reason: format!(
                "a related assertion compares `{operand}` with text the old `{name}` text {old_text:?} accepts and the new text {new_text:?} rejects, but static evidence does not tie `{operand}` to `{}.{name}` or to an error the test catches",
                owner.name
            ),
            next_step: format!(
                "Compare the text read from `{}.{name}`, or from the error the test catches, so the assertion observes the changed text.",
                owner.name
            ),
        });
    }
    Some(ClassAttrPinGap {
        discriminator: format!("class attribute `{name}` text {new_text:?}"),
        reason: format!(
            "no related assertion carries a literal that the old `{name}` text {old_text:?} accepts and the new text {new_text:?} rejects, so the tests reach `{}` without observing the changed text",
            owner.name
        ),
        next_step: "Add an assertion (for example `pytest.raises(..., match=...)`) that the old text satisfies and the new text does not.".to_string(),
    })
}

/// The name and literal of a line that is exactly `name = "text"` or
/// `name: T = "text"`.
fn assigned_string(line: &str) -> Option<(String, String)> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-attr>"), line.trim())
    else {
        return None;
    };
    let (target, value) = match module.body.as_slice() {
        [Stmt::Assign(assign)] => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        [Stmt::AnnAssign(assign)] => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    let Expr::Constant(constant) = value else {
        return None;
    };
    let ast::Constant::Str(text) = &constant.value else {
        return None;
    };
    Some((name.id.to_string(), text.clone()))
}

#[derive(Clone, Copy)]
enum Token {
    Char(char),
    Wildcard,
}

/// The text as characters with each `{...}` placeholder as one wildcard.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
            }
            out.push(Token::Wildcard);
        } else {
            out.push(Token::Char(ch));
        }
    }
    out
}

/// Whether some instantiation of the wildcards contains `literal` as a
/// substring (`pin.whole`: equals it). With `pin.regex`, a `.` in the literal
/// stands for any one character (`re.search` semantics); it never counts as
/// fixed text. With `strict`, at least half the literal must be fixed text;
/// otherwise at least one character (a placeholder alone would fit any text).
fn text_matches(tokens: &[Token], literal: &[char], pin: &PinLiteral, strict: bool) -> bool {
    // A text made only of placeholders can render as any literal. An empty
    // text has no placeholder and renders only as the empty string (#15646).
    if !strict && !tokens.is_empty() && tokens.iter().all(|token| matches!(token, Token::Wildcard))
    {
        return true;
    }
    let regex = pin.regex;
    let begins = if pin.whole { 0..=0 } else { 0..=tokens.len() };
    begins.into_iter().any(|begin| {
        let mut states = vec![(begin, 0usize, 0usize)];
        // `fixed` stays in the key: with a regex `.`, two paths to the same
        // `(i, j)` can align different literal characters to fixed text.
        let mut seen = std::collections::BTreeSet::new();
        while let Some((i, j, fixed)) = states.pop() {
            if !seen.insert((i, j, fixed)) {
                continue;
            }
            // At least half the literal must be fixed text of the constant, so
            // a placeholder cannot absorb the whole literal.
            if j == literal.len()
                && (if strict {
                    fixed * 2 >= literal.len()
                } else {
                    fixed >= 1
                })
                && (!pin.whole
                    || tokens.get(i..).is_some_and(|rest| {
                        rest.iter().all(|token| matches!(token, Token::Wildcard))
                    }))
            {
                return true;
            }
            match tokens.get(i) {
                Some(Token::Char(ch)) if literal.get(j) == Some(ch) => {
                    let exact = !(regex && *ch == '.');
                    states.push((i + 1, j + 1, fixed + usize::from(exact)))
                }
                Some(Token::Char(ch)) if regex && literal.get(j) == Some(&'.') && *ch != '\n' => {
                    states.push((i + 1, j + 1, fixed))
                }
                Some(Token::Wildcard) => {
                    states.push((i + 1, j, fixed));
                    if j < literal.len() {
                        states.push((i, j + 1, fixed));
                    }
                }
                _ => {}
            }
        }
        false
    })
}

/// Which names of one test body can carry the changed text (#15646): a name
/// bound to the error a `pytest.raises` / `assertRaises` block or an `except`
/// clause catches, or bound from an expression that reads the changed
/// attribute, names the owner class or reads another such name. A name with
/// any binding that does none of these is not tied, so a later rebinding to
/// an unrelated value fails closed.
struct OperandTies<'a> {
    attribute: &'a str,
    owner: &'a str,
    names: std::collections::BTreeSet<String>,
}

impl<'a> OperandTies<'a> {
    fn new(body_text: &str, attribute: &'a str, owner: &'a str) -> Self {
        let mut ties = Self {
            attribute,
            owner,
            names: std::collections::BTreeSet::new(),
        };
        let Ok(Mod::Module(module)) =
            parse_module_result(Path::new("<class-attr-ties>"), body_text)
        else {
            return ties;
        };
        // `(name, Some(value))` binds from an expression; `(name, None)` binds
        // the caught error.
        let mut bindings: Vec<(String, Option<Expr>)> = Vec::new();
        super::module_constants::visit_statements(&module.body, &mut |statement| match statement {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    bind_targets(target, Some(assign.value.as_ref()), &mut bindings);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = assign.value.as_deref() {
                    bind_targets(&assign.target, Some(value), &mut bindings);
                }
            }
            Stmt::With(with) => bind_with_items(&with.items, &mut bindings),
            Stmt::AsyncWith(with) => bind_with_items(&with.items, &mut bindings),
            Stmt::Try(statement) => bind_handlers(&statement.handlers, &mut bindings),
            Stmt::TryStar(statement) => bind_handlers(&statement.handlers, &mut bindings),
            _ => {}
        });
        // Grow to a fixed point: each round admits the names whose every
        // binding is tied through the names admitted so far.
        loop {
            let mut next = std::collections::BTreeSet::new();
            for (name, _) in &bindings {
                let tied = bindings
                    .iter()
                    .filter(|(bound, _)| bound == name)
                    .all(|(_, value)| value.as_ref().is_none_or(|value| ties.expr_is_tied(value)));
                if tied {
                    next.insert(name.clone());
                }
            }
            if next == ties.names {
                return ties;
            }
            ties.names = next;
        }
    }

    /// Whether `expr` reads the changed attribute, names the owner class or
    /// reads a tied name.
    fn expr_is_tied(&self, expr: &Expr) -> bool {
        let mut tied = false;
        super::module_constants::walk_expr(expr, &mut |node| match node {
            Expr::Attribute(attribute) if attribute.attr.as_str() == self.attribute => tied = true,
            Expr::Name(name)
                if name.id.as_str() == self.owner || self.names.contains(name.id.as_str()) =>
            {
                tied = true
            }
            _ => {}
        });
        tied
    }
}

/// Every plain name `target` binds, each from `value`.
fn bind_targets(target: &Expr, value: Option<&Expr>, out: &mut Vec<(String, Option<Expr>)>) {
    match target {
        Expr::Name(name) => out.push((name.id.to_string(), value.cloned())),
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                bind_targets(element, value, out);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                bind_targets(element, value, out);
            }
        }
        Expr::Starred(starred) => bind_targets(&starred.value, value, out),
        _ => {}
    }
}

/// `with pytest.raises(E) as exc` and `with self.assertRaises(E) as cm` bind
/// the caught error; any other `with ... as name` binds from its context.
fn bind_with_items(items: &[ast::WithItem], out: &mut Vec<(String, Option<Expr>)>) {
    for item in items {
        let Some(target) = item.optional_vars.as_deref() else {
            continue;
        };
        let catches = matches!(
            &item.context_expr,
            Expr::Call(call) if super::expr_full_name(&call.func).is_some_and(|callee| {
                matches!(
                    callee.rsplit('.').next(),
                    Some("raises" | "assertRaises" | "assertRaisesRegex")
                )
            })
        );
        bind_targets(target, (!catches).then_some(&item.context_expr), out);
    }
}

fn bind_handlers(handlers: &[ast::ExceptHandler], out: &mut Vec<(String, Option<Expr>)>) {
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        if let Some(name) = &handler.name {
            out.push((name.to_string(), None));
        }
    }
}

/// A literal an assertion pins the changed text with.
struct PinLiteral {
    text: String,
    /// The literal is a `re.search` pattern (`match=`, `assertRaisesRegex`).
    regex: bool,
    /// The literal must equal the whole text (`==`, `assertEqual`), not just
    /// occur in it (`in`, `assertIn`, a `match=` search).
    whole: bool,
    /// The expression the literal is compared with. `None` for a `match=` /
    /// `assertRaisesRegex` pattern, which is tied to the caught error by form.
    operand: Option<Expr>,
    /// The operand's source text, for the reason.
    operand_text: String,
}

/// The literals that can tell the old text from the new: the `match=` /
/// `assertRaisesRegex` pattern of the assertion head (only `.` allowed as
/// regex syntax), and the string operand of an `assert x == "..."`,
/// `assert "..." in x` or `assertEqual(x, "...")` in the assertion's gate. An
/// `assert a and b` pins through each operand it requires.
/// Call arguments, assert messages, `!=` and `not in` operands never pin, and
/// any statement that does not parse is skipped.
fn pinning_literals(text: &str, gate_text: &str) -> Vec<PinLiteral> {
    let mut out = Vec::new();
    if let Some(pattern) = super::message_pin::literal_message_pattern(text)
        && !pattern.chars().any(|c| "\\^$*+?()[]{}|\n".contains(c))
    {
        out.push(PinLiteral {
            text: pattern,
            regex: true,
            whole: false,
            operand: None,
            operand_text: String::new(),
        });
    }
    // The gate text keeps only an `and` chain's strongest conjuncts; the
    // assertion's own text still holds a weaker one the test also requires
    // (`assert f() == 1 and "text" in C.message`).
    for (source, statement) in gate_statements(gate_text)
        .into_iter()
        .chain(gate_statements(text))
    {
        let literals = match &statement {
            Stmt::Assert(assertion) => positive_conjuncts(&assertion.test)
                .into_iter()
                .filter_map(compared_literal)
                .collect(),
            Stmt::Expr(expression) => Vec::from_iter(assert_equal_literal(&expression.value)),
            _ => Vec::new(),
        };
        out.extend(literals.into_iter().map(|(text, whole, operand)| {
            let operand_text = source
                .get(operand.range().start().to_usize()..operand.range().end().to_usize())
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            PinLiteral {
                text,
                regex: false,
                whole,
                operand: Some(operand.clone()),
                operand_text,
            }
        }));
    }
    out
}

/// The statements of an assertion's gate text. The gate of one assertion can
/// span several physical lines (`assert str(\n    exc.value\n) == "..."`), so
/// the text is parsed whole (#15646). A gate whose comparison lost its
/// enclosing parentheses (`assert (\n    x\n    == "..."\n)`) is read inside
/// one pair. Text that still does not parse is read one physical line at a
/// time, and a line that does not parse is skipped.
fn gate_statements(gate_text: &str) -> Vec<(String, Stmt)> {
    let parse = |text: &str| match parse_module_result(Path::new("<class-attr-pin>"), text) {
        Ok(Mod::Module(module)) => Some(
            module
                .body
                .into_iter()
                .map(|statement| (text.to_string(), statement))
                .collect::<Vec<_>>(),
        ),
        _ => None,
    };
    let whole = gate_text.trim();
    parse(whole)
        .or_else(|| parse(&format!("assert ({})", whole.strip_prefix("assert ")?)))
        .unwrap_or_else(|| {
            gate_text
                .lines()
                .filter_map(|line| parse(line.trim()))
                .flatten()
                .collect()
        })
}

/// The operands an `assert` requires all at once: the test itself, or every
/// operand of a (nested) `and`. An `or` or a `not` requires none of its
/// operands, so it stays one opaque operand (#15646).
fn positive_conjuncts(test: &Expr) -> Vec<&Expr> {
    match test {
        Expr::BoolOp(operation) if operation.op == ast::BoolOp::And => operation
            .values
            .iter()
            .flat_map(positive_conjuncts)
            .collect(),
        _ => vec![test],
    }
}

/// The string operand of `x == "..."`, `"..." == x` (whole text) or
/// `"..." in x` (substring). Two constants compare nothing the owner made.
fn compared_literal(test: &Expr) -> Option<(String, bool, &Expr)> {
    let Expr::Compare(compare) = test else {
        return None;
    };
    let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    match op {
        ast::CmpOp::Eq => match (str_constant(&compare.left), str_constant(right)) {
            (Some(_), Some(_)) | (None, None) => None,
            (Some(text), None) => Some((text, true, right)),
            (None, Some(text)) => Some((text, true, compare.left.as_ref())),
        },
        ast::CmpOp::In if !is_literal_value(right) => {
            str_constant(&compare.left).map(|text| (text, false, right))
        }
        _ => None,
    }
}

/// The string argument of `self.assertEqual(x, "...")` (whole text) or
/// `self.assertIn("...", x)` (substring).
fn assert_equal_literal(value: &Expr) -> Option<(String, bool, &Expr)> {
    let Expr::Call(call) = value else {
        return None;
    };
    let callee = super::expr_full_name(&call.func)?;
    if !matches!(callee.rsplit('.').next(), Some("assertEqual" | "assertIn")) {
        return None;
    }
    let [first, second, ..] = call.args.as_slice() else {
        return None;
    };
    if callee.ends_with("assertIn") {
        if is_literal_value(second) {
            return None;
        }
        return str_constant(first).map(|text| (text, false, second));
    }
    match (str_constant(first), str_constant(second)) {
        (Some(_), Some(_)) | (None, None) => None,
        (Some(text), None) => Some((text, true, second)),
        (None, Some(text)) => Some((text, true, first)),
    }
}

/// A constant or a literal container: membership in it compares nothing the
/// owner made.
fn is_literal_value(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(_) | Expr::Tuple(_) | Expr::List(_) | Expr::Set(_) | Expr::Dict(_)
    )
}

fn str_constant(expr: &Expr) -> Option<String> {
    let Expr::Constant(constant) = expr else {
        return None;
    };
    let ast::Constant::Str(text) = &constant.value else {
        return None;
    };
    Some(text.clone())
}
