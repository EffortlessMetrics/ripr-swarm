//! RIPR-SPEC-0265: an owner whose whole body is one closure in an iterator
//! adaptor over a slice parameter (`xs.iter().filter(|&&x| x > 0).count()`).
//!
//! The closure runs once per element of the parameter, so a test call whose
//! argument for that parameter is a literal sequence of literal values shows
//! exactly which values the closure binding takes (rule 1), and a non-empty
//! such argument shows the pinned call evaluates the closure at least once
//! (rule 2). Every other shape keeps the pre-0265 reading: the closure is a
//! part of the tail evaluated only on some inputs, and its binding is a value
//! ripr cannot map to a test input.

use super::{evaluates_conditionally, has_unbounded_macro, whole_word_offsets};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::analysis::syntax::{HelperLoan, constant_table_column_around, parse_clean_source_file};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasGenericArgs, HasGenericParams, HasName},
};

/// The adaptors whose closure runs on each element the adaptor reaches.
const ADAPTORS: &[&str] = &["filter", "map", "any", "all"];

/// Terminal calls that consume the adaptor without a closure of their own.
const TERMINALS: &[&str] = &["count", "collect", "sum"];

/// An owner tail `P.iter().A(|PAT| E)[.T()]` admitted by RIPR-SPEC-0265.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) struct AdaptorTail {
    /// The slice parameter `P` the adaptor iterates.
    pub(in crate::analysis::classify) parameter: String,
    /// `P`'s position among the owner's non-`self` parameters, which is its
    /// argument position in a call of the owner.
    pub(in crate::analysis::classify) position: usize,
    /// The identifier the closure pattern binds.
    pub(in crate::analysis::classify) binding: String,
    /// How many `*` the binding may carry and still read the element: the
    /// adaptor's reference layers (`filter` hands `&&T`, the others `&T`)
    /// minus the `&` the pattern already strips.
    pub(in crate::analysis::classify) element_derefs: usize,
    /// The closure body `E`, whitespace-collapsed.
    pub(in crate::analysis::classify) closure_body: String,
    /// The whole tail, whitespace-collapsed.
    pub(in crate::analysis::classify) tail: String,
    /// The tail's first line, as an offset from the owner text's first line.
    pub(in crate::analysis::classify) tail_line_offset: usize,
    /// For `any` (`Some(true)`) and `all` (`Some(false)`): the closure value
    /// that stops the walk and decides the result. `None` for `filter` and
    /// `map`, which run the closure on every element.
    deciding: Option<bool>,
    /// When the closure body is one comparison of the binding: its operator
    /// and whether the binding is the left operand.
    comparison: Option<(String, bool)>,
    /// Whether the tail's `collect` relies on the bare name `Vec` meaning
    /// the standard vector, which the owner's file may rebind.
    collects_named_vec: bool,
    /// Whether that `collect` targets `Result<Vec<..>, ..>` (RIPR-SPEC-0265
    /// amendment, #9490), which relies on the bare name `Result` meaning the
    /// standard type as well.
    collects_named_result: bool,
}

impl AdaptorTail {
    /// Whether the tail's result keeps every closure value in the owner's
    /// file `source`: a `collect` that names a bare `Vec` holds only while
    /// that file binds no other item to `Vec` (`use .. as Vec`, `use x::Vec`,
    /// a glob outside `std` / `core` / `alloc`, `type Vec`, `struct Vec`,
    /// `enum Vec`, `union Vec`, `trait Vec`). An unread file fails closed.
    pub(in crate::analysis::classify) fn keeps_standard_vec(
        &self,
        source: Option<&str>,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> bool {
        if !self.collects_named_vec {
            return true;
        }
        let Some(source) = source else {
            return false;
        };
        let masked = mask_comments_and_strings(source);
        let names: &[&str] = if self.collects_named_result {
            &["Vec", "Result"]
        } else {
            &["Vec"]
        };
        names.iter().all(|name| {
            let declares = ["struct", "enum", "union", "type", "trait"]
                .iter()
                .any(|keyword| {
                    whole_word_offsets(&masked, keyword)
                        .into_iter()
                        .any(|offset| {
                            super::starts_with_word(
                                masked[offset + keyword.len()..].trim_start(),
                                name,
                            )
                        })
                });
            !declares && !super::declaring_file_rebinds(source, name, false, index)
        })
    }

    /// Whether the tail's `collect` targets `Result<Vec<..>, ..>`, which
    /// stops at the first `Err`.
    pub(in crate::analysis::classify) fn collects_result(&self) -> bool {
        self.collects_named_result
    }

    /// Whether `operand` is the closure binding read as one element of `P`:
    /// `x`, `*x` or `**x`, never more `*` than the pattern leaves.
    pub(in crate::analysis::classify) fn reads_element(&self, operand: &str) -> bool {
        let operand = operand.trim();
        let name = operand.trim_start_matches('*');
        let derefs = operand.len() - name.len();
        name == self.binding && derefs <= self.element_derefs
    }

    /// Whether the changed `expression` is the whole closure body: the
    /// comparison `E` itself, not a part of it.
    pub(in crate::analysis::classify) fn closure_body_is(&self, expression: &str) -> bool {
        collapse(expression.trim().trim_end_matches(';')) == self.closure_body
    }

    /// Whether one run (the elements one call passes, in order) reaches the
    /// boundary value `boundary`: some element equals it and, for `any` /
    /// `all`, the closure's current value on every other element of the run
    /// is the non-deciding one. A short-circuit walk may otherwise stop
    /// before the boundary element, or another element may decide the
    /// result whatever the boundary element gives. An element ripr cannot
    /// evaluate counts as deciding (fail closed).
    pub(in crate::analysis::classify) fn run_reaches_boundary(
        &self,
        run: &[String],
        boundary: &str,
    ) -> bool {
        let Some(at) = run.iter().position(|element| same_value(element, boundary)) else {
            return false;
        };
        let Some(deciding) = self.deciding else {
            return true;
        };
        let Some((operator, element_left)) = &self.comparison else {
            return false;
        };
        run.iter().enumerate().all(|(position, element)| {
            position == at
                || same_value(element, boundary)
                || evaluate(operator, *element_left, element, boundary)
                    .is_some_and(|value| value != deciding)
        })
    }

    /// Whether the changed `expression` is the whole tail.
    pub(in crate::analysis::classify) fn tail_is(&self, expression: &str) -> bool {
        let expression = collapse(expression.trim().trim_end_matches(';'));
        let expression = expression
            .strip_prefix("return ")
            .map_or(expression.as_str(), str::trim);
        expression == self.tail
    }
}

/// A deliberately closed split/map collector. Standard str::split(char) visits
/// at least one element on every input, including the empty string. This is
/// a whole-tail receipt, not the slice-adaptor position/element receipt.
pub(super) fn admitted_split_string_tail(
    owner: &FunctionSummary,
    expression: &str,
    before: Option<&str>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<()> {
    // Keep this first producer local and closed: an unread external trait or
    // re-export must not supply a by-value to_string/map/collect interceptor.
    if !owner.item.has_body
        || index
            .files()
            .iter()
            .any(|(path, facts)| *path != owner.file && !facts.source.trim().is_empty())
    {
        return None;
    }
    let source = &index.files().get(&owner.file)?.source;
    if source.contains("no_implicit_prelude")
        || [
            "str", "Vec", "String", "From", "Iterator", "ToString", "std", "core", "alloc",
        ]
        .into_iter()
        .any(|name| super::wrapper_may_be_rebound(name, index))
        || index.functions().iter().any(|function| {
            matches!(
                function.name.as_str(),
                "split" | "map" | "collect" | "trim" | "to_string" | "from"
            )
        })
    {
        return None;
    }
    let parsed_source = parse_clean_source_file(source)?;
    if parsed_source
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .any(|attr| {
            let text: String = attr
                .syntax()
                .text()
                .to_string()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            text != "#[test]"
                && !crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(&text)
        })
        || source.contains("macro_rules")
        || parsed_source
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .any(|call| {
                !call
                    .syntax()
                    .ancestors()
                    .any(|node| ast::Fn::can_cast(node.kind()))
            })
    {
        return None;
    }
    if parsed_source
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|item| {
            let text = item.syntax().text().to_string();
            let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            !(text == "usesuper::*;"
                || ["usestd::", "usecore::", "usealloc::"]
                    .into_iter()
                    .any(|prefix| text.starts_with(prefix)))
        })
    {
        return None;
    }
    let parse = parse_clean_source_file(&owner.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.async_token().is_some()
        || function.const_token().is_some()
        || function.generic_param_list().is_some()
        || function.body()?.statements().next().is_some()
    {
        return None;
    }
    let tail = function.body()?.tail_expr()?;
    if collapse(&tail.syntax().text().to_string())
        != collapse(expression.trim().trim_end_matches(';'))
    {
        return None;
    }
    fn shape(function: &ast::Fn, tail: ast::Expr) -> Option<(String, String)> {
        let compact = |text: String| {
            text.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        let collect = method_call(&tail)?;
        if method_name(&collect)? != "collect"
            || collect.generic_arg_list().is_some()
            || collect.arg_list()?.args().next().is_some()
            || compact(collect_target(function, &collect)) != "Vec<String>"
        {
            return None;
        }
        let map = method_call(&collect.receiver()?)?;
        if method_name(&map)? != "map" || map.generic_arg_list().is_some() {
            return None;
        }
        let mut args = map.arg_list()?.args();
        let (Some(callback), None) = (args.next(), args.next()) else {
            return None;
        };
        let split = if compact(callback.syntax().text().to_string()) == "String::from" {
            let trim = method_call(&map.receiver()?)?;
            if method_name(&trim)? != "map" || trim.generic_arg_list().is_some() {
                return None;
            }
            let mut args = trim.arg_list()?.args();
            let (Some(callback), None) = (args.next(), args.next()) else {
                return None;
            };
            if compact(callback.syntax().text().to_string()) != "str::trim" {
                return None;
            }
            method_call(&trim.receiver()?)?
        } else {
            let ast::Expr::ClosureExpr(closure) = callback else {
                return None;
            };
            let (binding, refs) = closure_binding(&closure)?;
            if refs != 0
                || compact(closure.syntax().text().to_string())
                    != format!("|{binding}|{binding}.trim().to_string()")
            {
                return None;
            }
            method_call(&map.receiver()?)?
        };
        if method_name(&split)? != "split" || split.generic_arg_list().is_some() {
            return None;
        }
        let mut args = split.arg_list()?.args();
        let (Some(ast::Expr::Literal(separator)), None) = (args.next(), args.next()) else {
            return None;
        };
        if !matches!(separator.kind(), ast::LiteralKind::Char(_)) {
            return None;
        }
        let ast::Expr::PathExpr(receiver) = split.receiver()? else {
            return None;
        };
        let parameter = single_segment(&receiver)?;
        let mut parameters = function.param_list()?.params();
        let (Some(param), None) = (parameters.next(), parameters.next()) else {
            return None;
        };
        if compact(param.pat()?.syntax().text().to_string()) != parameter
            || compact(param.ty()?.syntax().text().to_string()) != "&str"
        {
            return None;
        }
        Some((parameter, separator.syntax().text().to_string()))
    }
    let current = shape(&function, tail)?;
    let before = before?;
    let previous = parse_clean_source_file(&format!(
        "fn ripr_previous(list: &str) -> Vec<String> {{ {before} }}"
    ))?;
    // Parse the old expression with the actual parameter spelling.
    let previous_fn = previous
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let previous_body = previous_fn.body()?;
    let previous_tail = previous_body.tail_expr()?;
    let previous_shape = shape(&function, previous_tail)?;
    (current == previous_shape).then_some(())
}

/// The owner's admitted adaptor tail: the body holds no statement, only the
/// tail, so the parameter is not rebound and the tail is the only exit.
pub(in crate::analysis::classify) fn owner_adaptor_tail(
    owner: &FunctionSummary,
) -> Option<AdaptorTail> {
    if !owner.item.has_body {
        return None;
    }
    adaptor_tail_of(&owner.body)
}

/// The owner's adaptor tail when rules 1 and 2 may read it: admitted by
/// [`owner_adaptor_tail`], and its `collect`, if any, builds the standard
/// `Vec` in the owner's file ([`AdaptorTail::keeps_standard_vec`]). The
/// owner-return pin, activation and same-test pairing all ask this one
/// question.
pub(in crate::analysis::classify) fn admitted_owner_adaptor_tail(
    owner: &FunctionSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<AdaptorTail> {
    let tail = owner_adaptor_tail(owner)?;
    let source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    tail.keeps_standard_vec(source, index).then_some(tail)
}

/// [`owner_adaptor_tail`] over the owner's text from `fn` to its closing
/// brace.
pub(in crate::analysis::classify) fn adaptor_tail_of(body: &str) -> Option<AdaptorTail> {
    // Most owners iterate nothing; skip the parse for them.
    if !body.contains(".iter()") {
        return None;
    }
    let masked = mask_comments_and_strings(body);
    if has_unbounded_macro(&masked)
        || !whole_word_offsets(&masked, "return").is_empty()
        || masked.contains('?')
    {
        return None;
    }
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.async_token().is_some() || function.const_token().is_some() {
        return None;
    }
    let block = function.body()?;
    if block.statements().next().is_some() {
        return None;
    }
    let tail = block.tail_expr()?;
    let mut call = method_call(&tail)?;
    let mut terminal = None;
    if TERMINALS.contains(&method_name(&call)?.as_str()) {
        if call.arg_list()?.args().next().is_some() {
            return None;
        }
        terminal = Some(call.clone());
        call = method_call(&call.receiver()?)?;
    }
    let adaptor = method_name(&call)?;
    if !ADAPTORS.contains(&adaptor.as_str()) || call.generic_arg_list().is_some() {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let (Some(ast::Expr::ClosureExpr(closure)), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let iter = method_call(&call.receiver()?)?;
    if method_name(&iter)?.as_str() != "iter"
        || iter.generic_arg_list().is_some()
        || iter.arg_list()?.args().next().is_some()
    {
        return None;
    }
    let ast::Expr::PathExpr(receiver) = iter.receiver()? else {
        return None;
    };
    let parameter = single_segment(&receiver)?;
    let position = slice_parameter_position(&function, &parameter)?;
    let (binding, pattern_refs) = closure_binding(&closure)?;
    let layers = if adaptor == "filter" { 2 } else { 1 };
    let element_derefs = layers - pattern_refs.min(layers);
    if pattern_refs > layers {
        return None;
    }
    let closure_body = closure.body()?;
    if !unconditional_closure_body(&closure_body, &binding)
        || !admitted_consumer(&function, &adaptor, terminal.as_ref(), &closure_body)
    {
        return None;
    }
    let deciding = match adaptor.as_str() {
        "any" => Some(true),
        "all" => Some(false),
        _ => None,
    };
    let comparison = binding_comparison(&closure_body, &binding, layers - pattern_refs);
    let collects_named_vec = terminal
        .as_ref()
        .is_some_and(|terminal| method_name(terminal).as_deref() == Some("collect"));
    let collects_named_result = collects_named_vec
        && terminal
            .as_ref()
            .is_some_and(|terminal| collect_target(&function, terminal).starts_with("Result<"));
    Some(AdaptorTail {
        parameter,
        position,
        binding,
        element_derefs,
        closure_body: collapse(&closure_body.syntax().text().to_string()),
        tail: collapse(&tail.syntax().text().to_string()),
        tail_line_offset: body
            .get(..usize::from(tail.syntax().text_range().start()))?
            .matches('\n')
            .count(),
        deciding,
        comparison,
        collects_named_vec,
        collects_named_result,
    })
}

/// Whether the adaptor and its terminal keep every closure value in the
/// owner's result, so a changed closure value changes what the owner
/// returns. Admitted: `filter` + `count`, `filter` / `map` + `collect` into a
/// `Vec`, `map` + `sum` over an arithmetic body, and `any` / `all` with no
/// terminal. Refused (fail closed): `map` + `count` (ignores the closure
/// value), `filter` + `sum` (an element equal to the additive identity
/// contributes nothing whether kept or dropped), `collect` into anything not
/// provably a `Vec` (a set loses order and multiplicity), `map` + `sum` over
/// a comparison or cast, a bare `filter` / `map` (a lazy iterator), and a
/// terminal after `any` / `all`.
fn admitted_consumer(
    function: &ast::Fn,
    adaptor: &str,
    terminal: Option<&ast::MethodCallExpr>,
    closure_body: &ast::Expr,
) -> bool {
    let Some(terminal) = terminal else {
        return matches!(adaptor, "any" | "all");
    };
    let Some(name) = method_name(terminal) else {
        return false;
    };
    match (adaptor, name.as_str()) {
        ("filter", "count") => terminal.generic_arg_list().is_none(),
        ("filter", "collect") => {
            collects_into_vec(function, terminal)
                && !result_of_vec(&collect_target(function, terminal))
        }
        ("map", "collect") => collects_into_vec(function, terminal),
        ("map", "sum") => arithmetic_body(closure_body),
        _ => false,
    }
}

/// Whether `collect` provably builds a `Vec`: a `collect::<Vec<..>>()`
/// turbofish, or no turbofish and an owner return type `Vec<..>`.
fn collects_into_vec(function: &ast::Fn, terminal: &ast::MethodCallExpr) -> bool {
    let target = collect_target(function, terminal);
    target.starts_with("Vec<") && target.ends_with('>') || result_of_vec(&target)
}

/// The type `collect` builds, collapsed: the turbofish argument, else the
/// owner's return type, with a `std::vec::` / `alloc::vec::` prefix removed.
fn collect_target(function: &ast::Fn, terminal: &ast::MethodCallExpr) -> String {
    let target = match terminal.generic_arg_list() {
        Some(arguments) => {
            let mut arguments = arguments.generic_args();
            let (Some(argument), None) = (arguments.next(), arguments.next()) else {
                return String::new();
            };
            argument.syntax().text().to_string()
        }
        None => match function.ret_type().and_then(|ret| ret.ty()) {
            Some(ty) => ty.syntax().text().to_string(),
            None => return String::new(),
        },
    };
    let target = collapse(&target);
    ["std::vec::", "alloc::vec::"]
        .iter()
        .find_map(|prefix| target.strip_prefix(prefix))
        .unwrap_or(&target)
        .to_string()
}

/// `Result<Vec<..>, ..>`: a short-circuiting collect whose `Ok` keeps every
/// closure value in order and whose first `Err` is the owner's result, so a
/// changed closure value still changes what the owner returns (#9490).
fn result_of_vec(target: &str) -> bool {
    target
        .strip_prefix("Result<")
        .is_some_and(|inner| inner.trim_start().starts_with("Vec<") && inner.ends_with('>'))
}

/// Whether a `map` body summed by `sum` is arithmetic: no comparison, no
/// `!` and no cast, so no closure value is a `bool` folded into a count.
fn arithmetic_body(body: &ast::Expr) -> bool {
    body.syntax().descendants_with_tokens().all(|element| {
        !matches!(
            element.kind(),
            ra_ap_syntax::SyntaxKind::CAST_EXPR
                | ra_ap_syntax::SyntaxKind::L_ANGLE
                | ra_ap_syntax::SyntaxKind::R_ANGLE
                | ra_ap_syntax::SyntaxKind::LTEQ
                | ra_ap_syntax::SyntaxKind::GTEQ
                | ra_ap_syntax::SyntaxKind::EQ2
                | ra_ap_syntax::SyntaxKind::NEQ
                | ra_ap_syntax::SyntaxKind::BANG
                | ra_ap_syntax::SyntaxKind::TRUE_KW
                | ra_ap_syntax::SyntaxKind::FALSE_KW
        )
    })
}

/// The comparison operator of a closure body `x OP v` / `v OP x`, and
/// whether the binding (with at most `derefs` `*`) is the left operand.
fn binding_comparison(body: &ast::Expr, binding: &str, derefs: usize) -> Option<(String, bool)> {
    let ast::Expr::BinExpr(comparison) = body else {
        return None;
    };
    let operator = comparison.op_token()?.text().to_string();
    if !matches!(operator.as_str(), "<" | "<=" | ">" | ">=" | "==" | "!=") {
        return None;
    }
    let reads = |operand: Option<ast::Expr>| {
        operand.is_some_and(|operand| {
            let text = collapse(&operand.syntax().text().to_string());
            let name = text.trim_start_matches('*');
            name == binding && text.len() - name.len() <= derefs
        })
    };
    match (reads(comparison.lhs()), reads(comparison.rhs())) {
        (true, false) => Some((operator, true)),
        (false, true) => Some((operator, false)),
        _ => None,
    }
}

/// The value of `element OP boundary` (or `boundary OP element`) for two
/// plain numeric literals of one kind (both integers or both floats);
/// `None` for anything else.
fn evaluate(operator: &str, element_left: bool, element: &str, boundary: &str) -> Option<bool> {
    let ordering = match (numeric(element)?, numeric(boundary)?) {
        (Number::Integer(element), Number::Integer(boundary)) => element.cmp(&boundary),
        (Number::Float(element), Number::Float(boundary)) => element.partial_cmp(&boundary)?,
        _ => return None,
    };
    let ordering = if element_left {
        ordering
    } else {
        ordering.reverse()
    };
    Some(match operator {
        "<" => ordering.is_lt(),
        "<=" => ordering.is_le(),
        ">" => ordering.is_gt(),
        ">=" => ordering.is_ge(),
        "==" => ordering.is_eq(),
        "!=" => ordering.is_ne(),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Number {
    Integer(i128),
    Float(f64),
}

fn numeric(text: &str) -> Option<Number> {
    let text = text.trim().replace('_', "");
    let digits = text.strip_prefix('-').unwrap_or(&text);
    if !digits.starts_with(|character: char| character.is_ascii_digit())
        || !digits
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
    {
        return None;
    }
    if text.contains('.') {
        text.parse().ok().map(Number::Float)
    } else {
        text.parse().ok().map(Number::Integer)
    }
}

/// Two literal spellings of one value: equal text, or equal numbers.
pub(in crate::analysis::classify) fn same_value(left: &str, right: &str) -> bool {
    left.trim() == right.trim()
        || numeric(left)
            .zip(numeric(right))
            .is_some_and(|(left, right)| left == right)
}

/// RIPR-SPEC-0265 rule 2: whether the pinned owner call `call_text` passes
/// the iterated parameter (argument `position`) a value whose every run
/// ripr reads as a literal sequence, and at least one run is non-empty, so
/// the closure runs at least once on the pinned input. The argument may be
/// the literal itself, a column of a constant-row `for` table in the test,
/// or, for an assertion borrowed from a test-local helper (`loan`), the
/// helper's parameter, read at each of the test's eager calls of the
/// helper. Anything ripr cannot read refuses (fail closed).
pub(in crate::analysis::classify) fn pinned_call_runs_closure(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    position: usize,
) -> bool {
    call_argument_texts(call_text, name)
        .and_then(|arguments| arguments.get(position).cloned())
        .and_then(|argument| argument_sequences(test, loan, &argument, call_text))
        .is_some_and(|runs| runs.iter().any(|elements| !elements.is_empty()))
}

/// RIPR-SPEC-0360: whether some run of the pinned owner call walks a
/// non-empty literal sequence at `position` and pins a nonzero integer
/// literal. `expected` is the assertion's expected operand: the literal
/// itself, or (for an assertion borrowed from a test-local helper) one of the
/// helper's parameters, read at each of the test's eager calls of the helper.
/// A direct call reads only a literal sequence and a literal expectation;
/// anything else refuses (fail closed).
pub(in crate::analysis::classify) fn pinned_run_sums_to_nonzero(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    position: usize,
    expected: &str,
) -> bool {
    pinned_run_accepts(
        test,
        loan,
        call_text,
        name,
        position,
        expected,
        &|elements, want| !elements.is_empty() && nonzero_integer_literal(want),
    )
}

/// [`pinned_run_sums_to_nonzero`] with the per-run judgment supplied: some
/// run of the pinned call, read as a literal element sequence and a literal
/// expected value, must satisfy `accept`. A run ripr cannot read as both is
/// never offered to `accept` (fail closed).
pub(in crate::analysis::classify) fn pinned_run_accepts(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    position: usize,
    expected: &str,
    accept: &dyn Fn(&[String], &str) -> bool,
) -> bool {
    let Some(argument) =
        call_argument_texts(call_text, name).and_then(|arguments| arguments.get(position).cloned())
    else {
        return false;
    };
    let expected = expected.trim();
    match loan {
        None if literal_sequence(&argument).is_some() => {
            literal_sequence(&argument).is_some_and(|elements| accept(&elements, expected))
        }
        // A constant-row table (`for (xs, want) in [(&[3, 4], 7), ..]`) runs
        // the call once per row: some row must walk a non-empty sequence and
        // pin a nonzero literal in the same row. Both columns must be
        // readable constant-row cells of one table, or the pin refuses.
        None => table_row_accepts(test, call_text, &argument, expected, accept),
        Some(loan) => {
            let parameter =
                |text: &str| loan.parameters.iter().position(|name| name == text.trim());
            let Some(walked) = parameter(&argument) else {
                return false;
            };
            let expected_parameter = parameter(expected);
            loan.call_lines.iter().any(|line| {
                let Some(text) = line
                    .checked_sub(test.start_line)
                    .and_then(|offset| test.body.lines().nth(offset))
                else {
                    return false;
                };
                if call_count(text, &loan.name) != 1 {
                    return false;
                }
                let Some(arguments) = call_argument_texts(text, &loan.name) else {
                    return false;
                };
                let pinned = match expected_parameter {
                    Some(index) => arguments.get(index).map(String::as_str),
                    None => Some(expected),
                };
                arguments
                    .get(walked)
                    .and_then(|sequence| literal_sequence(sequence))
                    .is_some_and(|elements| {
                        pinned.is_some_and(|value| accept(&elements, value.trim()))
                    })
            })
        }
    }
}

/// [`pinned_run_accepts`] through one constant-row table: both the
/// walked argument and the expected value are plain identifiers bound by the
/// same table loop, and some row pairs a non-empty literal sequence with a
/// nonzero integer literal. A short row, a cell that is not a literal and a
/// loop that can leave early have no column, so the pin refuses.
fn table_row_accepts(
    test: &TestSummary,
    call_text: &str,
    argument: &str,
    expected: &str,
    accept: &dyn Fn(&[String], &str) -> bool,
) -> bool {
    let (argument, expected) = (argument.trim(), expected.trim());
    if !super::is_plain_identifier(argument) || !super::is_plain_identifier(expected) {
        return false;
    }
    let mut found = test.body.match_indices(call_text);
    let Some((at, _)) = found.next().filter(|_| !call_text.is_empty()) else {
        return false;
    };
    if found.next().is_some() {
        return false;
    }
    let (Some(sequences), Some(wanted)) = (
        constant_table_column_around(&test.body, argument, at),
        constant_table_column_around(&test.body, expected, at),
    ) else {
        return false;
    };
    sequences.len() == wanted.len()
        && sequences
            .iter()
            .zip(&wanted)
            .map(|(cell, want)| literal_sequence(cell).map(|elements| (elements, want)))
            .collect::<Option<Vec<_>>>()
            .is_some_and(|rows| {
                rows.iter()
                    .any(|(elements, want)| accept(elements, want.as_str()))
            })
}

/// A decimal integer literal other than zero, with an optional sign, digit
/// separators and a built-in integer suffix (`12`, `-3`, `1_000u32`).
fn nonzero_integer_literal(text: &str) -> bool {
    let text = text.strip_prefix('-').unwrap_or(text);
    let digits_end = text
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '_'))
        .unwrap_or(text.len());
    let (digits, suffix) = text.split_at(digits_end);
    let digits: String = digits.chars().filter(|ch| *ch != '_').collect();
    !digits.is_empty()
        && digits.chars().any(|ch| ch != '0')
        && matches!(
            suffix,
            "" | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
        )
}

/// The element sequences `argument` takes over every run of the call that
/// passes it, or `None` when any run is unreadable. `site` is the text of
/// the call (or the assertion holding it); a constant-row table column is
/// read only when that text occurs exactly once in the test and sits inside
/// the table's loop body, so a same-named item outside the loop is not read
/// as the table's rows (#8012).
pub(in crate::analysis::classify) fn argument_sequences(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    argument: &str,
    site: &str,
) -> Option<Vec<Vec<String>>> {
    if let Some(elements) = literal_sequence(argument) {
        return Some(vec![elements]);
    }
    let name = argument.trim();
    if !super::is_plain_identifier(name) {
        return None;
    }
    match loan {
        Some(loan) => {
            let index = loan
                .parameters
                .iter()
                .position(|parameter| parameter == name)?;
            if loan.call_lines.is_empty() {
                return None;
            }
            loan.call_lines
                .iter()
                .map(|line| {
                    let text = test.body.lines().nth(line.checked_sub(test.start_line)?)?;
                    if call_count(text, &loan.name) != 1 {
                        return None;
                    }
                    let arguments = call_argument_texts(text, &loan.name)?;
                    literal_sequence(arguments.get(index)?)
                })
                .collect()
        }
        None => {
            let mut found = test.body.match_indices(site);
            let (at, _) = found.next().filter(|_| !site.is_empty())?;
            if found.next().is_some() {
                return None;
            }
            constant_table_column_around(&test.body, name, at)?
        }
        .iter()
        .map(|cell| literal_sequence(cell))
        .collect(),
    }
}

/// How many calls of `name` (the whole word followed by `(`) `text` holds,
/// outside comments and strings. A line holding more than one cannot say
/// which call a per-call fact meant, so RIPR-SPEC-0265 reads it as
/// unreadable (fail closed).
pub(in crate::analysis::classify) fn call_count(text: &str, name: &str) -> usize {
    let masked = mask_comments_and_strings(text);
    whole_word_offsets(&masked, name)
        .into_iter()
        .filter(|offset| {
            // A turbofish or macro call counts too, so it can only overcount
            // (fail closed), never hide a second call on the line.
            let rest = masked[offset + name.len()..].trim_start();
            rest.starts_with('(') || rest.starts_with("::<") || rest.starts_with('!')
        })
        .count()
}

/// The top-level argument texts of the first call of `name` in `text`. A
/// turbofish call (`name::<u8>(..)`) reads like the plain call (#15277), so
/// an argument gate such as the empty-walk refusal still sees its arguments.
pub(in crate::analysis::classify) fn call_argument_texts(
    text: &str,
    name: &str,
) -> Option<Vec<String>> {
    let masked = mask_comments_and_strings(text);
    let open = whole_word_offsets(&masked, name)
        .into_iter()
        .map(|offset| {
            let end = offset + name.len();
            end + crate::analysis::extract::turbofish_len(&masked[end..])
        })
        .find(|end| masked[*end..].starts_with('('))?;
    let close = super::matching_close(&masked, open, b'(', b')')?;
    Some(split_top_level(&text[open + 1..close]))
}

/// The top-level comma-separated parts of `text`.
pub(in crate::analysis::classify) fn top_level_arguments(text: &str) -> Vec<String> {
    split_top_level(text)
}

fn split_top_level(text: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(text);
    let mut arguments = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (offset, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                arguments.push(text[start..offset].trim().to_string());
                start = offset + 1;
            }
            _ => {}
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        arguments.push(last.to_string());
    }
    arguments
}

fn method_call(expression: &ast::Expr) -> Option<ast::MethodCallExpr> {
    match expression {
        ast::Expr::MethodCallExpr(call) => Some(call.clone()),
        _ => None,
    }
}

fn method_name(call: &ast::MethodCallExpr) -> Option<String> {
    Some(call.name_ref()?.text().to_string())
}

fn single_segment(path: &ast::PathExpr) -> Option<String> {
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    Some(segment.name_ref()?.text().to_string())
}

/// `P`'s position among the owner's non-`self` parameters when `P` is a
/// plain identifier parameter of a slice-like type (`&[T]`, `&mut [T]`,
/// `[T; N]`, `&Vec<T>`, `Vec<T>`), whose `iter` is the slice's own.
fn slice_parameter_position(function: &ast::Fn, parameter: &str) -> Option<usize> {
    let list = function.param_list()?;
    let mut found = None;
    for (position, param) in list.params().enumerate() {
        let ast::Pat::IdentPat(pattern) = param.pat()? else {
            continue;
        };
        if pattern.name()?.text() != parameter {
            continue;
        }
        if found.is_some()
            || pattern.ref_token().is_some()
            || pattern.mut_token().is_some()
            || pattern.pat().is_some()
            || !slice_like_type(&param.ty()?.syntax().text().to_string())
        {
            return None;
        }
        found = Some(position);
    }
    found
}

/// The argument positions of the owner's slice-like parameters that the
/// changed `expression` walks (`P.iter()`, `P.into_iter()`, `P.iter_mut()`).
/// An empty literal passed at such a position leaves the walk with nothing
/// to visit, so the changed tail cannot show on that input (#9444).
pub(in crate::analysis::classify) fn iterated_slice_positions(
    owner_body: &str,
    expression: &str,
) -> Vec<usize> {
    // Whitespace around `.` and `(` is not significant to the parser.
    let compact: String = expression
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let owner_text = collapse(owner_body);
    let Some(parse) = parse_clean_source_file(owner_body) else {
        return Vec::new();
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return Vec::new();
    };
    let Some(list) = function.param_list() else {
        return Vec::new();
    };
    let mut positions = Vec::new();
    for (position, param) in list.params().enumerate() {
        let (Some(ast::Pat::IdentPat(pattern)), Some(ty)) = (param.pat(), param.ty()) else {
            continue;
        };
        let Some(name) = pattern.name() else {
            continue;
        };
        let name = name.text().to_string();
        if !slice_like_type(&ty.syntax().text().to_string()) {
            continue;
        }
        // A local `let` of the same name may rebind the parameter.
        if owner_text.contains(&format!("let {name}"))
            || owner_text.contains(&format!("let mut {name}"))
        {
            continue;
        }
        let walked = whole_word_offsets(&compact, &name)
            .into_iter()
            .any(|offset| {
                // `row.values.iter()` walks a field, not the parameter.
                !compact[..offset].ends_with('.')
                    && [".iter()", ".into_iter()", ".iter_mut()"]
                        .iter()
                        .any(|walk| compact[offset + name.len()..].starts_with(walk))
            });
        if walked {
            positions.push(position);
        }
    }
    positions
}

/// Whether the pinned call `call_text` passes an empty literal sequence on
/// every run at `position`, so a walk over that parameter visits nothing.
pub(in crate::analysis::classify) fn pinned_call_passes_only_empty(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    position: usize,
) -> bool {
    call_argument_texts(call_text, name)
        .and_then(|arguments| arguments.get(position).cloned())
        .and_then(|argument| argument_sequences(test, loan, &argument, call_text))
        .is_some_and(|runs| runs.iter().all(Vec::is_empty))
}

fn slice_like_type(ty: &str) -> bool {
    let ty = collapse(ty);
    let mut rest = ty.as_str();
    if let Some(referent) = rest.strip_prefix('&') {
        rest = referent.trim_start();
        if let Some(lifetime) = rest.strip_prefix('\'') {
            let end = lifetime
                .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .unwrap_or(lifetime.len());
            rest = lifetime[end..].trim_start();
        }
        if let Some(mutable) = rest.strip_prefix("mut ") {
            rest = mutable.trim_start();
        }
    }
    rest.starts_with('[') || rest.starts_with("Vec<")
}

/// The identifier the closure's single parameter binds, and how many `&`
/// its pattern strips: `x`, `&x` or `&&x`. A typed, `mut`, `ref` or
/// destructuring parameter, a `move` / `async` closure, or a closure with a
/// declared return type is not read.
fn closure_binding(closure: &ast::ClosureExpr) -> Option<(String, usize)> {
    if closure.move_token().is_some()
        || closure.async_token().is_some()
        || closure.ret_type().is_some()
        || closure.static_token().is_some()
    {
        return None;
    }
    let list = closure.param_list()?;
    let mut params = list.params();
    let (Some(param), None) = (params.next(), params.next()) else {
        return None;
    };
    if param.ty().is_some() {
        return None;
    }
    let mut pattern = param.pat()?;
    let mut refs = 0usize;
    loop {
        match pattern {
            ast::Pat::RefPat(reference) if reference.mut_token().is_none() => {
                refs += 1;
                pattern = reference.pat()?;
            }
            ast::Pat::IdentPat(ident)
                if ident.ref_token().is_none()
                    && ident.mut_token().is_none()
                    && ident.pat().is_none() =>
            {
                return Some((ident.name()?.text().to_string(), refs));
            }
            _ => return None,
        }
    }
}

/// Whether the closure body evaluates every part on every call: no nested
/// closure, `&&`, `||`, branch, loop, early exit, `?`, `.await` or macro,
/// no block, and no variable other than the binding (a captured local
/// would be an input the element rows do not carry).
fn unconditional_closure_body(body: &ast::Expr, binding: &str) -> bool {
    unconditional_body_over(body, &|name| name == binding)
}

/// [`unconditional_closure_body`] with the names a bare path may read given
/// by `reads` (a constant-like name is always allowed).
pub(super) fn unconditional_body_over(body: &ast::Expr, reads: &dyn Fn(&str) -> bool) -> bool {
    if matches!(body, ast::Expr::BlockExpr(_)) {
        return false;
    }
    let text = body.syntax().text().to_string();
    let masked = mask_comments_and_strings(&text);
    if evaluates_conditionally(&masked)
        || masked.contains('?')
        || !super::macro_invocations(&masked).is_empty()
        || ["return", "await", "async", "yield", "unsafe"]
            .iter()
            .any(|keyword| !whole_word_offsets(&masked, keyword).is_empty())
    {
        return false;
    }
    body.syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .all(|path| {
            let Some(path) = path.path() else {
                return false;
            };
            let Some(last) = path
                .segment()
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string())
            else {
                return false;
            };
            if path.qualifier().is_none() {
                reads(&last) || constant_like(&last)
            } else {
                constant_like(&last)
            }
        })
}

fn constant_like(name: &str) -> bool {
    name.chars().any(|character| character.is_ascii_uppercase())
        && name.chars().all(|character| {
            character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
        })
}

/// The elements of a literal sequence argument: `&[a, b]`, `[a, b]`,
/// `vec![a, b]` or `&vec![a, b]`, where every element is one literal value
/// (an integer or float without suffix, possibly negated, `true`, `false`,
/// or a char literal). `Some(vec![])` for an empty sequence; `None` for any
/// other argument (a local, a repeat `[v; n]`, a range, a call, a suffixed
/// or computed element).
pub(in crate::analysis::classify) fn literal_sequence(argument: &str) -> Option<Vec<String>> {
    let argument = argument.trim();
    let argument = argument.strip_prefix('&').map_or(argument, str::trim_start);
    let inner = if let Some(rest) = argument.strip_prefix("vec!") {
        rest.trim_start().strip_prefix('[')?.strip_suffix(']')?
    } else {
        argument.strip_prefix('[')?.strip_suffix(']')?
    };
    let mut elements = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    // A plain string element (`"1"`) is read whole: no escape, so its
    // closing quote is the next one and a comma inside it is not a separator.
    let mut in_string = false;
    for (offset, character) in inner.char_indices() {
        if in_string {
            match character {
                '"' => in_string = false,
                '\\' => return None,
                _ => {}
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' => return None,
            ',' if depth == 0 => {
                elements.push(inner[start..offset].trim());
                start = offset + 1;
            }
            _ => {}
        }
    }
    if in_string {
        return None;
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        elements.push(last);
    }
    elements
        .into_iter()
        .map(|element| {
            (literal_element(element) || plain_string_element(element)).then(|| element.to_string())
        })
        .collect()
}

/// `"text"` with no escape, no inner quote and no raw prefix: a value ripr
/// can count as a run element but never compares as a boundary.
fn plain_string_element(element: &str) -> bool {
    element
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .is_some_and(|body| !body.contains('"') && !body.contains('\\'))
}

/// A comparison boundary ripr reads as a literal: its trimmed text is one
/// whole plain literal of the kind [`literal_sequence`] reads as an element
/// (an unsuffixed decimal integer or float, possibly negated, `true`,
/// `false`, or a char). Anything else (`0x7f`, `1e3`, `10u8`, `2 + 2`) is
/// not read from its leading digits; the boundary stays unresolved unless
/// it is a same-file constant.
pub(in crate::analysis::classify) fn literal_boundary(text: &str) -> Option<String> {
    let text = text.trim();
    literal_element(text).then(|| text.to_string())
}

fn literal_element(element: &str) -> bool {
    if matches!(element, "true" | "false") {
        return true;
    }
    if let Some(body) = element
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return match body.len() {
            1 => body != "\\" && body != "'",
            2 => body.starts_with('\\') && matches!(&body[1..], "n" | "t" | "r" | "0" | "\\" | "'"),
            _ => false,
        };
    }
    let digits = element.strip_prefix('-').unwrap_or(element);
    let mut dots = 0usize;
    digits.starts_with(|character: char| character.is_ascii_digit())
        && !digits.ends_with('.')
        && !digits.ends_with('_')
        && digits.chars().all(|character| {
            if character == '.' {
                dots += 1;
            }
            character.is_ascii_digit() || character == '_' || character == '.'
        })
        && dots <= 1
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
