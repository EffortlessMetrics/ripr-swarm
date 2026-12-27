//! #22068: an assertion on a part of the returned value that the changed text
//! cannot reach.
//!
//! `Angle::new(self.turns * 2, self.label)` changes what `turns` holds. A test
//! that compares `Angle::new(5, 2).twice().label` passes whatever the change
//! computes, yet it spells `Angle` and `new` in its own input, and those names
//! were taken as a sight of the changed line.
//!
//! The changed text must sit in one part of a value the owner returns: a field
//! of a struct literal, an element of a tuple or tuple struct, or an argument
//! of a function whose body is only such a value, also when plain setters
//! follow it (`Angle::new(a, b).with_label(c)`). The assertion must read the
//! owner's result, and every read of it must pick a part that the changed text
//! does not feed. Anything this module cannot read keeps the previous answer.
//! It narrows credit and never adds any.

use super::reveal::assertion_comparison_operands;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
use crate::analysis::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasArgList, HasName},
};
use std::collections::{BTreeMap, BTreeSet};

/// Constructors that call each other are followed this far.
const MAX_CONSTRUCTOR_HOPS: usize = 3;

/// Methods that hand on the value they are called on, or a view of it.
const SAME_VALUE_METHODS: [&str; 7] = [
    "as_deref", "as_mut", "as_ref", "clone", "expect", "to_owned", "unwrap",
];

/// The parts of a value the changed owner returns, and whether the changed
/// text feeds each one.
pub(in crate::analysis) struct ReturnedParts<'a> {
    index: &'a RustIndex,
    owner: &'a FunctionSummary,
    /// The returned type's name, when it is a struct.
    type_name: Option<String>,
    fed_by_change: BTreeMap<String, bool>,
}

impl<'a> ReturnedParts<'a> {
    /// `None` unless the changed text sits in one or more parts of a value the
    /// owner returns and leaves another part alone.
    pub(in crate::analysis) fn read(
        probe: &Probe,
        owner: &'a FunctionSummary,
        index: &'a RustIndex,
    ) -> Option<Self> {
        if probe.family != ProbeFamily::ReturnValue {
            return None;
        }
        let before = probe.before.as_deref()?;
        let body = owner.body.as_str();
        let line = line_range(body, probe.location.line.checked_sub(owner.start_line)?)?;
        let function = parsed_function(body)?;
        let value = function
            .syntax()
            .descendants()
            .filter_map(ast::Expr::cast)
            .find(|value| {
                value.syntax().text_range().intersect(line).is_some()
                    && is_built_value(value)
                    && is_returned(value.syntax(), function.syntax())
            })?;
        let parts = direct_parts(&value)?;
        let changed = changed_parts(&value, &parts, line, before, body)?;
        if changed.is_empty() || may_affect_other_parts(&function, &parts, &changed) {
            return None;
        }
        let own_type = own_type_of(owner);
        let (type_name, fed_by_change) =
            feed(index, &value, &parts, &changed, own_type.as_deref(), 0)?;
        fed_by_change.values().any(|fed| !fed).then_some(Self {
            index,
            owner,
            type_name,
            fed_by_change,
        })
    }

    /// Whether `assertion` compares the owner's result only through parts the
    /// changed text does not feed.
    pub(in crate::analysis) fn only_untouched_read_by(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
    ) -> bool {
        self.reads_untouched(test, assertion).unwrap_or(false)
    }

    fn reads_untouched(&self, test: &TestSummary, assertion: &OracleFact) -> Option<bool> {
        let operands = assertion_comparison_operands(&assertion.text)?;
        let test_function = parsed_function(test.body.as_str())?;
        let mut read_any = false;
        for operand in operands {
            let source = format!("fn probe() {{ {operand}\n }}");
            let function = parsed_function(&source)?;
            let operand = function.body()?.stmt_list()?.tail_expr()?;
            read_any |= self.operand_reads(operand.syntax(), &test_function)?;
        }
        Some(read_any)
    }

    /// Whether the operand reads the owner's result. `None` when one read
    /// takes more than an untouched part, or cannot be followed.
    fn operand_reads(&self, operand: &SyntaxNode, test: &ast::Fn) -> Option<bool> {
        if has_macro(operand) {
            return None;
        }
        let mut read_any = false;
        for call in operand
            .descendants()
            .filter(|node| self.is_owner_call(node))
        {
            self.picks_untouched(&call, operand)?;
            read_any = true;
        }
        for name in free_names(operand) {
            let text = name.text().to_string();
            if is_constant_name(&text) {
                continue;
            }
            if self.local_holds_result(&text, test, 0)? {
                self.picks_untouched(&path_expression(&name)?, operand)?;
                read_any = true;
            }
        }
        Some(read_any)
    }

    /// Whether local `name` of the test is the owner's result: `Some(false)`
    /// when nothing it is made from calls the owner.
    fn local_holds_result(&self, name: &str, test: &ast::Fn, hops: usize) -> Option<bool> {
        if hops > 4 {
            return None;
        }
        let mut bindings = test
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
        let binding = bindings.next()?;
        if bindings.next().is_some() {
            return None;
        }
        let statement = binding.syntax().parent().and_then(ast::LetStmt::cast)?;
        let value = statement.initializer()?;
        if has_macro(value.syntax()) {
            return None;
        }
        if value
            .syntax()
            .descendants()
            .any(|node| self.is_owner_call(&node))
        {
            // `let r = start.twice();` holds the result. A later write
            // through a `mut` local could store anything in it.
            return (binding.mut_token().is_none()
                && self.is_owner_call(same_value_source(&value)?.syntax()))
            .then_some(true);
        }
        for inner in free_names(value.syntax()) {
            let inner = inner.text().to_string();
            if inner == name
                || !is_constant_name(&inner) && self.local_holds_result(&inner, test, hops + 1)?
            {
                return None;
            }
        }
        Some(false)
    }

    fn is_owner_call(&self, node: &SyntaxNode) -> bool {
        let name = self.owner.name.as_str();
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            return call.name_ref().is_some_and(|called| called.text() == name);
        }
        ast::CallExpr::cast(node.clone())
            .and_then(|call| call_path(&call))
            .and_then(|path| last_name(&path))
            .is_some_and(|called| called == name)
    }

    /// `Some` when what `operand` takes from the result at `node` is one
    /// untouched part.
    fn picks_untouched(&self, node: &SyntaxNode, operand: &SyntaxNode) -> Option<()> {
        let mut at = node.clone();
        // A setter the test calls on the result replaces what a field holds.
        let mut fed = self.fed_by_change.clone();
        while at != *operand {
            let parent = at.parent()?;
            if let Some(field) = ast::FieldExpr::cast(parent.clone()) {
                return (fed.get(&field_name(&field)?) == Some(&false)).then_some(());
            }
            if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
                if call.receiver()?.syntax() != &at {
                    return None;
                }
                let method = call.name_ref()?.text().to_string();
                let arguments = call.arg_list()?.args().collect::<Vec<_>>();
                if self.declares_method(&method) {
                    if let Some(type_name) = self.type_name.as_deref()
                        && !arguments.is_empty()
                    {
                        let given = vec![false; arguments.len()];
                        apply_setter(self.index, type_name, &method, &given, &mut fed)?;
                        at = parent;
                        continue;
                    }
                    return (fed == self.fed_by_change
                        && arguments.is_empty()
                        && self.getter_reads_untouched(&method))
                    .then_some(());
                }
                if method == "map" {
                    let [ast::Expr::ClosureExpr(closure)] = arguments.as_slice() else {
                        return None;
                    };
                    return (fed == self.fed_by_change && self.closure_reads_untouched(closure))
                        .then_some(());
                }
                if !SAME_VALUE_METHODS.contains(&method.as_str()) {
                    return None;
                }
            } else if !matches!(
                parent.kind(),
                SyntaxKind::PAREN_EXPR | SyntaxKind::TRY_EXPR | SyntaxKind::REF_EXPR
            ) {
                return None;
            }
            at = parent;
        }
        None
    }

    fn is_untouched(&self, part: &str) -> bool {
        self.fed_by_change.get(part) == Some(&false)
    }

    /// Whether the workspace declares any function of this name that takes a
    /// receiver, so the call may not be the standard one.
    fn declares_method(&self, method: &str) -> bool {
        named(self.index, method).any(|function| function.impl_context != FunctionImplContext::Free)
    }

    fn getter_reads_untouched(&self, method: &str) -> bool {
        let Some(type_name) = self.type_name.as_deref() else {
            return false;
        };
        associated(self.index, type_name, method)
            .and_then(|getter| parsed_function(getter.body.as_str()))
            .and_then(|getter| getter.body())
            .is_some_and(|body| self.reads_only_untouched(body.syntax(), "self"))
    }

    fn closure_reads_untouched(&self, closure: &ast::ClosureExpr) -> bool {
        let Some(parameters) = closure.param_list() else {
            return false;
        };
        let parameters = parameters.params().collect::<Vec<_>>();
        let [parameter] = parameters.as_slice() else {
            return false;
        };
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return false;
        };
        pattern
            .name()
            .zip(closure.body())
            .is_some_and(|(name, body)| self.reads_only_untouched(body.syntax(), &name.text()))
    }

    /// Whether `code` uses the value `name` only through untouched parts.
    fn reads_only_untouched(&self, code: &SyntaxNode, name: &str) -> bool {
        if has_macro(code) {
            return false;
        }
        let uses = code
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .filter(|path| path.syntax().text() == name)
            .collect::<Vec<_>>();
        !uses.is_empty()
            && uses.iter().all(|path| {
                path.syntax()
                    .parent()
                    .and_then(ast::FieldExpr::cast)
                    .and_then(|field| field_name(&field))
                    .is_some_and(|part| self.is_untouched(&part))
            })
    }
}

/// One written part of a built value: its name, its text's range, and the
/// range of the value alone (`self.label` in `label: self.label`).
struct Part {
    name: String,
    range: TextRange,
    value: TextRange,
}

fn parsed_function(text: &str) -> Option<ast::Fn> {
    parse_clean_source_file_memoized(text)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
}

fn line_range(text: &str, line: usize) -> Option<TextRange> {
    let start = text
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>();
    let written = text.get(start..)?.lines().next()?;
    let indent = written.len() - written.trim_start().len();
    Some(TextRange::new(
        TextSize::try_from(start + indent).ok()?,
        TextSize::try_from(start + written.trim_end().len()).ok()?,
    ))
}

fn is_built_value(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::RecordExpr(_) | ast::Expr::TupleExpr(_) => true,
        ast::Expr::CallExpr(call) => {
            call_path(call).is_some_and(|path| !is_wrapper(&path.syntax().text().to_string()))
        }
        ast::Expr::MethodCallExpr(call) => call
            .receiver()
            .is_some_and(|receiver| is_built_value(&receiver)),
        _ => false,
    }
}

fn is_wrapper(path: &str) -> bool {
    matches!(path, "Ok" | "Some")
}

/// Whether the owner returns `value` as it is, or inside `Ok(..)`/`Some(..)`.
fn is_returned(value: &SyntaxNode, function: &SyntaxNode) -> bool {
    let mut at = value.clone();
    while let Some(parent) = at.parent() {
        if parent == *function {
            return true;
        }
        let passes = match parent.kind() {
            SyntaxKind::RETURN_EXPR => return !inside_closure(&parent, function),
            SyntaxKind::PAREN_EXPR
            | SyntaxKind::MATCH_ARM_LIST
            | SyntaxKind::MATCH_EXPR
            | SyntaxKind::BLOCK_EXPR => true,
            SyntaxKind::STMT_LIST => ast::StmtList::cast(parent.clone())
                .and_then(|list| list.tail_expr())
                .is_some_and(|tail| tail.syntax() == &at),
            SyntaxKind::IF_EXPR => ast::IfExpr::cast(parent.clone())
                .and_then(|branch| branch.condition())
                .is_some_and(|condition| condition.syntax() != &at),
            SyntaxKind::MATCH_ARM => ast::MatchArm::cast(parent.clone())
                .and_then(|arm| arm.expr())
                .is_some_and(|result| result.syntax() == &at),
            SyntaxKind::ARG_LIST => parent
                .parent()
                .and_then(ast::CallExpr::cast)
                .and_then(|call| call_path(&call))
                .is_some_and(|path| is_wrapper(&path.syntax().text().to_string())),
            SyntaxKind::CALL_EXPR => at.kind() == SyntaxKind::ARG_LIST,
            _ => false,
        };
        if !passes {
            return false;
        }
        at = parent;
    }
    false
}

fn inside_closure(node: &SyntaxNode, function: &SyntaxNode) -> bool {
    node.ancestors()
        .take_while(|ancestor| ancestor != function)
        .any(|ancestor| {
            matches!(ancestor.kind(), SyntaxKind::CLOSURE_EXPR | SyntaxKind::FN)
                || ast::BlockExpr::cast(ancestor).is_some_and(|block| {
                    block.async_token().is_some() || block.try_block_modifier().is_some()
                })
        })
}

/// The parts written in `value`: named fields, or positions of a tuple or of
/// the call's arguments.
fn direct_parts(value: &ast::Expr) -> Option<Vec<Part>> {
    let positional = |values: Vec<ast::Expr>| {
        values
            .iter()
            .enumerate()
            .map(|(position, value)| Part {
                name: position.to_string(),
                range: value.syntax().text_range(),
                value: value.syntax().text_range(),
            })
            .collect()
    };
    match value {
        ast::Expr::RecordExpr(record) => record
            .record_expr_field_list()?
            .fields()
            .map(|field| {
                Some(Part {
                    name: field.field_name()?.text().to_string(),
                    range: field.syntax().text_range(),
                    value: field.expr()?.syntax().text_range(),
                })
            })
            .collect(),
        ast::Expr::TupleExpr(tuple) => Some(positional(tuple.fields().collect())),
        ast::Expr::CallExpr(call) => Some(positional(call.arg_list()?.args().collect())),
        ast::Expr::MethodCallExpr(call) => {
            let mut parts = direct_parts(&call.receiver()?)?;
            let earlier = parts.len();
            parts.extend(
                call.arg_list()?
                    .args()
                    .enumerate()
                    .map(|(position, value)| Part {
                        name: setter_argument(earlier, position),
                        range: value.syntax().text_range(),
                        value: value.syntax().text_range(),
                    }),
            );
            Some(parts)
        }
        _ => None,
    }
}

/// The part name of a setter's argument. `earlier` parts stand before the
/// setter's own, so two setters never share a name.
fn setter_argument(earlier: usize, position: usize) -> String {
    format!("{earlier}@{position}")
}

/// The names of the parts whose text differs from `before`, the changed
/// line's old text. `None` when more than parts may have changed.
fn changed_parts(
    value: &ast::Expr,
    parts: &[Part],
    line: TextRange,
    before: &str,
    body: &str,
) -> Option<BTreeSet<String>> {
    let text = |range: TextRange| body.get(usize::from(range.start())..usize::from(range.end()));
    let whole = value.syntax().text_range();
    if line.contains_range(whole) {
        // The value stands on the changed line: the rest of the line must be
        // the same, and so must every part but the changed ones.
        let head = text(TextRange::new(line.start(), whole.start()))?;
        let tail = text(TextRange::new(whole.end(), line.end()))?;
        let old = before
            .trim()
            .strip_prefix(head)?
            .strip_suffix(tail)
            .or_else(|| {
                before
                    .trim()
                    .strip_prefix(head)?
                    .strip_suffix(tail.trim_end_matches(';'))
            })?;
        let source = format!("fn probe() {{ {old}\n }}");
        let old_value = parsed_function(&source)?.body()?.stmt_list()?.tail_expr()?;
        let old_parts = direct_parts(&old_value)?;
        let same_shape = old_value.syntax().kind() == value.syntax().kind()
            && built_name(&old_value) == built_name(value)
            && spread_text(&old_value) == spread_text(value)
            && old_parts.len() == parts.len();
        if !same_shape {
            return None;
        }
        return parts
            .iter()
            .zip(&old_parts)
            .filter_map(|(new, old)| {
                if new.name != old.name {
                    return Some(None);
                }
                let old_text =
                    source.get(usize::from(old.range.start())..usize::from(old.range.end()));
                (text(new.range) != old_text).then(|| Some(new.name.clone()))
            })
            .collect();
    }
    // One line of a value written over several: all of it lies in the parts,
    // apart from the comma after them.
    let on_line = parts
        .iter()
        .filter(|part| {
            part.range
                .intersect(line)
                .is_some_and(|shared| !shared.is_empty())
        })
        .collect::<Vec<_>>();
    let (first, last) = (on_line.first()?, on_line.last()?);
    let trailing = text(TextRange::new(last.range.end().min(line.end()), line.end()))?;
    if first.range.start() > line.start() || !matches!(trailing.trim(), "" | ",") {
        return None;
    }
    // The old line must hold as many parts, so positions still agree.
    if on_line.len() == 1
        && line.contains_range(first.range)
        && parsed_function(&format!(
            "fn probe() {{ probe({}\n) }}",
            before.trim().trim_end_matches(',')
        ))
        .and_then(|probe| probe.body()?.stmt_list()?.tail_expr())
        .is_some_and(|call| {
            !matches!(value, ast::Expr::RecordExpr(_))
                && direct_parts(&call).is_none_or(|old| old.len() != 1)
        })
    {
        return None;
    }
    Some(on_line.iter().map(|part| part.name.clone()).collect())
}

/// The path a struct literal or call names.
fn built_name(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::RecordExpr(record) => Some(record.path()?.syntax().text().to_string()),
        ast::Expr::CallExpr(call) => Some(call.expr()?.syntax().text().to_string()),
        ast::Expr::MethodCallExpr(call) => Some(format!(
            "{}.{}/{}",
            built_name(&call.receiver()?)?,
            call.name_ref()?.text(),
            call.arg_list()?.args().count()
        )),
        _ => None,
    }
}

fn spread_text(value: &ast::Expr) -> Option<String> {
    let record = match value {
        ast::Expr::RecordExpr(record) => record,
        ast::Expr::MethodCallExpr(call) => return spread_text(&call.receiver()?),
        _ => return None,
    };
    Some(
        record
            .record_expr_field_list()?
            .spread()?
            .syntax()
            .text()
            .to_string(),
    )
}

/// Whether evaluating a changed part may write what another part reads: it
/// calls or assigns while the owner holds something it can write through.
fn may_affect_other_parts(function: &ast::Fn, parts: &[Part], changed: &BTreeSet<String>) -> bool {
    let writes = function
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::MUT_KW);
    writes
        && parts
            .iter()
            .filter(|part| changed.contains(&part.name))
            .any(|part| {
                function
                    .syntax()
                    .descendants()
                    .filter(|node| part.range.contains_range(node.text_range()))
                    .any(|node| {
                        matches!(
                            node.kind(),
                            SyntaxKind::CALL_EXPR
                                | SyntaxKind::METHOD_CALL_EXPR
                                | SyntaxKind::MACRO_EXPR
                                | SyntaxKind::BLOCK_EXPR
                        ) || ast::BinExpr::cast(node).is_some_and(|operation| {
                            matches!(operation.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                        })
                    })
            })
}

type Fed = (Option<String>, BTreeMap<String, bool>);

/// The parts of the value `value` builds, each with whether a changed part
/// feeds it. Follows a constructor into its body.
fn feed(
    index: &RustIndex,
    value: &ast::Expr,
    parts: &[Part],
    changed: &BTreeSet<String>,
    own_type: Option<&str>,
    hops: usize,
) -> Option<Fed> {
    let as_written = || {
        parts
            .iter()
            .map(|part| (part.name.clone(), changed.contains(&part.name)))
            .collect::<BTreeMap<_, _>>()
    };
    let call = match value {
        ast::Expr::TupleExpr(_) => return Some((None, as_written())),
        ast::Expr::RecordExpr(record) => {
            let name = resolved_type(&record.path()?, own_type)?;
            return Some((Some(name), as_written()));
        }
        ast::Expr::MethodCallExpr(call) => {
            let receiver = call.receiver()?;
            let earlier = direct_parts(&receiver)?;
            let (type_name, mut fed) = feed(index, &receiver, &earlier, changed, own_type, hops)?;
            let given = (0..call.arg_list()?.args().count())
                .map(|position| changed.contains(&setter_argument(earlier.len(), position)))
                .collect::<Vec<_>>();
            apply_setter(
                index,
                type_name.as_deref()?,
                &call.name_ref()?.text(),
                &given,
                &mut fed,
            )?;
            return Some((type_name, fed));
        }
        ast::Expr::CallExpr(call) => call,
        _ => return None,
    };
    let path = call_path(call)?;
    let name = last_name(&path)?;
    let constructor = match path.qualifier() {
        Some(qualifier) => associated(index, &resolved_type(&qualifier, own_type)?, &name)?,
        None if name.starts_with(|first: char| first.is_uppercase()) => {
            // `Pair(a, b)`, a tuple struct. A function of that name is not.
            return named(index, &name)
                .next()
                .is_none()
                .then(|| Some((resolved_type(&path, own_type), as_written())))?;
        }
        None => {
            let mut declared = named(index, &name)
                .filter(|function| function.impl_context == FunctionImplContext::Free);
            declared.next().filter(|_| declared.next().is_none())?
        }
    };
    if hops >= MAX_CONSTRUCTOR_HOPS || constructor.source_role.is_evidence_role() {
        return None;
    }
    let function = parsed_function(constructor.body.as_str())?;
    let list = function.param_list()?;
    let parameters = simple_parameters(&list)?;
    if list.self_param().is_some() || parameters.len() != parts.len() {
        return None;
    }
    let statements = function.body()?.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    let mut built = statements.tail_expr()?;
    // `try_new` that only wraps the value.
    while let ast::Expr::CallExpr(wrapper) = &built {
        if !is_wrapper(&call_path(wrapper)?.syntax().text().to_string()) {
            break;
        }
        built = wrapper.arg_list()?.args().next()?;
    }
    let changed_parameters = parameters
        .iter()
        .enumerate()
        .filter(|(position, _)| changed.contains(&position.to_string()))
        .map(|(_, name)| name.as_str())
        .collect::<BTreeSet<_>>();
    let mentions = |range: TextRange| {
        function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| range.contains_range(token.text_range()))
            .any(|token| {
                changed_parameters.contains(token.text())
                    // `format!("{turns}")` names a parameter in its text.
                    || token.kind() == SyntaxKind::STRING && token.text().contains('{')
            })
    };
    let inner_parts = direct_parts(&built)?;
    let inner_changed = inner_parts
        .iter()
        .filter(|part| mentions(part.value))
        .map(|part| part.name.clone())
        .collect::<BTreeSet<_>>();
    let inner_text = inner_parts
        .iter()
        .map(|part| part.range)
        .collect::<Vec<_>>();
    // `..base(turns)` would feed fields that are not written out.
    let outside = function
        .body()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            !inner_text
                .iter()
                .any(|range| range.contains_range(token.text_range()))
        })
        .any(|token| changed_parameters.contains(token.text()));
    if outside {
        return None;
    }
    feed(
        index,
        &built,
        &inner_parts,
        &inner_changed,
        own_type_of(constructor).as_deref(),
        hops + 1,
    )
}

/// Read `type_name::method` as a setter: it takes `self`, only assigns fields
/// (`self.label = label;`) and returns `self`. Each assigned field is then fed
/// by the change when its new value reads a `given` argument that is.
fn apply_setter(
    index: &RustIndex,
    type_name: &str,
    method: &str,
    given: &[bool],
    fed: &mut BTreeMap<String, bool>,
) -> Option<()> {
    let setter = associated(index, type_name, method)?;
    let function = parsed_function(setter.body.as_str())?;
    let list = function.param_list()?;
    if list.self_param()?.amp_token().is_some() || has_macro(function.syntax()) {
        return None;
    }
    let parameters = simple_parameters(&list)?;
    if parameters.len() != given.len() {
        return None;
    }
    let body = function.body()?.stmt_list()?;
    if body.tail_expr()?.syntax().text() != "self" {
        return None;
    }
    let mut assigned = Vec::new();
    for statement in body.statements() {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::BinExpr(assignment) = statement.expr()? else {
            return None;
        };
        let ast::Expr::FieldExpr(target) = assignment.lhs()? else {
            return None;
        };
        let value = assignment.rhs()?;
        if assignment.op_kind()? != (ast::BinaryOp::Assignment { op: None })
            || target.expr()?.syntax().text() != "self"
        {
            return None;
        }
        let names = free_names(value.syntax());
        // `self.label = self.turns` carries one field into another.
        if value
            .syntax()
            .descendants_with_tokens()
            .any(|element| element.kind() == SyntaxKind::SELF_KW)
        {
            return None;
        }
        let reads_change = parameters.iter().zip(given).any(|(parameter, changed)| {
            *changed && names.iter().any(|name| name.text() == parameter.as_str())
        });
        assigned.push((field_name(&target)?, reads_change));
    }
    if assigned.is_empty() {
        return None;
    }
    fed.extend(assigned);
    Some(())
}

/// The parameter names after `self`, when each is one plain name.
fn simple_parameters(list: &ast::ParamList) -> Option<Vec<String>> {
    list.params()
        .map(|parameter| match parameter.pat()? {
            ast::Pat::IdentPat(pattern) if pattern.pat().is_none() => {
                Some(pattern.name()?.text().to_string())
            }
            _ => None,
        })
        .collect()
}

/// The plain type a one- or many-segment path names, with `Self` read as
/// `own_type`.
fn resolved_type(path: &ast::Path, own_type: Option<&str>) -> Option<String> {
    let name = last_name(path)?;
    if name == "Self" {
        return own_type.map(str::to_string);
    }
    Some(name)
}

fn own_type_of(function: &FunctionSummary) -> Option<String> {
    match &function.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type.clone()),
        _ => None,
    }
}

fn named<'a>(index: &'a RustIndex, name: &str) -> impl Iterator<Item = &'a FunctionSummary> {
    let functions = index.functions();
    index
        .call_identity_memos
        .function_positions_named(index, name.strip_prefix("r#").unwrap_or(name))
        .iter()
        .filter_map(move |&position| functions.get(position))
}

/// The one function `type_name::name`, declared in an inherent impl.
fn associated<'a>(
    index: &'a RustIndex,
    type_name: &str,
    name: &str,
) -> Option<&'a FunctionSummary> {
    let mut declared =
        named(index, name).filter(|function| own_type_of(function).as_deref() == Some(type_name));
    let only = declared.next()?;
    (declared.next().is_none() && matches!(only.item.container, FunctionContainer::Inherent { .. }))
        .then_some(only)
}

fn call_path(call: &ast::CallExpr) -> Option<ast::Path> {
    match call.expr()? {
        ast::Expr::PathExpr(path) => path.path(),
        _ => None,
    }
}

fn last_name(path: &ast::Path) -> Option<String> {
    Some(path.segment()?.name_ref()?.text().to_string())
}

fn field_name(field: &ast::FieldExpr) -> Option<String> {
    field
        .name_ref()
        .map(|name| name.text().to_string())
        .or_else(|| field.index_token().map(|index| index.text().to_string()))
}

fn has_macro(node: &SyntaxNode) -> bool {
    node.descendants()
        .any(|inner| inner.kind() == SyntaxKind::MACRO_CALL)
}

fn is_constant_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
}

/// The single names `node` reads as values, without those a closure inside
/// it binds and those it calls.
fn free_names(node: &SyntaxNode) -> Vec<ast::NameRef> {
    let bound = node
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| Some(pattern.name()?.text().to_string()))
        .collect::<BTreeSet<_>>();
    node.descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| {
            path.syntax()
                .parent()
                .and_then(ast::CallExpr::cast)
                .is_none_or(|call| {
                    call.expr()
                        .is_none_or(|callee| callee.syntax() != path.syntax())
                })
        })
        .filter_map(|path| path.path())
        .filter(|path| path.qualifier().is_none())
        .filter_map(|path| path.segment()?.name_ref())
        .filter(|name| !bound.contains(&*name.text()))
        .collect()
}

fn path_expression(name: &ast::NameRef) -> Option<SyntaxNode> {
    name.syntax()
        .ancestors()
        .find(|node| node.kind() == SyntaxKind::PATH_EXPR)
}

/// The expression whose value `value` hands on unchanged.
fn same_value_source(value: &ast::Expr) -> Option<ast::Expr> {
    let mut at = value.clone();
    loop {
        at = match &at {
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            ast::Expr::TryExpr(inner) => inner.expr()?,
            ast::Expr::RefExpr(inner) => inner.expr()?,
            ast::Expr::MethodCallExpr(call)
                if call
                    .name_ref()
                    .is_some_and(|name| SAME_VALUE_METHODS.contains(&&*name.text())) =>
            {
                call.receiver()?
            }
            _ => return Some(at),
        };
    }
}
