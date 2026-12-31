//! Statements that leave the owner before a changed line can run (#20142;
//! extends RIPR-SPEC-0260).
//!
//! Every statement that precedes the changed line, in its own block or in a
//! block that encloses it, is read from the parsed module:
//!
//! - one that leaves on every input (`return`, `raise`, an `if`/`else` whose
//!   arms all leave, a `try` whose body and handlers leave, `while True:`
//!   without `break`, ...) means no input runs the changed line;
//! - an `if` arm that leaves excludes the inputs its condition accepts;
//! - a `for` whose body leaves excludes every input not shown to iterate
//!   nothing;
//! - a `match` with a leaving `case` excludes every input not shown to take
//!   none of those cases.
//!
//! An exit nested deeper than that (a `return` under an `if` inside a loop) is
//! not read, and neither is a `try` body that only may raise: both keep the
//! existing verdict.

use super::super::PythonOwner;
use super::super::arm_activation::builtin_classes_intact;
use super::super::arm_activation::{ScalarKind, scalar_kind};
use super::super::boundary::{CallRow, literal_value};
use super::super::guard_atoms::{RowSubject, guard_condition_holds, row_subject};
use super::super::module_constants::{PythonModuleConstant, mentions_identifier};
use super::super::module_parse::parse_module_shared;
use super::super::oracles::constant_truth;
use super::compare_literal_values;
use rustpython_parser::ast::{self, Expr, Mod, Pattern, Ranged, Stmt};
use rustpython_parser::{Mode, parse};

/// The exits that stand between the owner header and a changed line.
#[derive(Default)]
pub(super) struct EarlierExits {
    /// The first statement that leaves on every input: its keyword and line.
    pub(super) always: Option<(&'static str, usize)>,
    /// The statements that leave for some inputs, in source order.
    pub(super) conditional: Vec<EarlierExit>,
}

/// One statement that leaves the owner for some inputs.
pub(super) struct EarlierExit {
    /// 0-based index of the line that decides the exit.
    pub(super) line: usize,
    kind: ExitKind,
}

enum ExitKind {
    /// `if COND:` / `while COND:` with a leaving body.
    Condition(String),
    /// `for TARGET in ITERABLE:` with a leaving body.
    Loop {
        target: String,
        iterable: String,
        /// The iterable when it is a bare name.
        name: Option<String>,
        /// When the loop sits under `if COND:`, passage requires `COND` first.
        enclosing_condition: Option<String>,
    },
    /// `match SUBJECT:` with at least one leaving `case`.
    Match {
        subject: String,
        /// Per case: pattern, display text, optional guard, whether it leaves, body line span.
        cases: Vec<(Pattern, String, Option<String>, bool, usize, usize)>,
    },
}

impl EarlierExit {
    /// The condition a row satisfies to leave here, spelled for the reason
    /// text. `None` when no condition can be named.
    pub(super) fn condition(&self) -> Option<String> {
        match &self.kind {
            ExitKind::Condition(condition) => Some(condition.clone()),
            ExitKind::Loop { name, .. } => name.as_ref().map(|name| format!("len({name}) > 0")),
            ExitKind::Match { subject, cases } => Some(format!(
                "{subject} matches {}",
                cases
                    .iter()
                    .filter(|(_, _, _, leaves, _, _)| *leaves)
                    .map(|(_, pattern, _, _, _, _)| pattern.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            )),
        }
    }

    /// The line and text of an `if` / `while` condition, which runs whenever
    /// the owner gets this far, so a comparison in it can raise (#21846).
    pub(super) fn tested_condition(&self) -> Option<(usize, String)> {
        match &self.kind {
            ExitKind::Condition(condition) => Some((self.line, condition.clone())),
            ExitKind::Loop { .. } | ExitKind::Match { .. } => None,
        }
    }

    /// The statement header, for an exit no input is shown to get past.
    pub(super) fn header(&self) -> String {
        match &self.kind {
            ExitKind::Condition(condition) => format!("if {condition}"),
            ExitKind::Loop {
                target, iterable, ..
            } => format!("for {target} in {iterable}"),
            ExitKind::Match { subject, .. } => format!("match {subject}"),
        }
    }

    /// Whether this exit stands in the way unless a row is shown to get past
    /// it. An unread `if` condition keeps the verdict instead (#7392).
    pub(super) fn needs_proof_of_passage(&self) -> bool {
        !matches!(self.kind, ExitKind::Condition(_))
    }

    /// The name a deleted line's old side may read: only an exit over a
    /// declared parameter is trusted there.
    pub(super) fn reads_only_parameters(&self, parameters: &[String]) -> bool {
        match &self.kind {
            ExitKind::Condition(condition) => {
                super::super::deleted_lines::guard_names_only_parameters(condition, parameters)
            }
            ExitKind::Loop { name, .. } => {
                name.as_ref().is_some_and(|name| parameters.contains(name))
            }
            ExitKind::Match { subject, .. } => parameters.contains(subject),
        }
    }

    /// Replace a condition's text (module tuple constants are spelled out).
    pub(super) fn map_condition(&mut self, spell: impl Fn(&str, usize) -> String) {
        if let ExitKind::Condition(condition) = &mut self.kind {
            *condition = spell(condition, self.line);
        }
    }

    /// `Some(true)` when the row certainly leaves here, `Some(false)` when it
    /// certainly gets past, `None` when static evidence cannot tell.
    pub(super) fn leaves(
        &self,
        owner: &PythonOwner,
        row: &CallRow,
        constants: &[PythonModuleConstant],
        owner_source: &str,
    ) -> Option<bool> {
        match &self.kind {
            ExitKind::Condition(condition) => {
                guard_condition_holds(owner, condition, self.line, row, constants, owner_source)
            }
            ExitKind::Loop {
                iterable,
                enclosing_condition,
                ..
            } => {
                if let Some(condition) = enclosing_condition {
                    match enclosing_condition_holds(
                        owner,
                        condition,
                        self.line,
                        row,
                        constants,
                        owner_source,
                    ) {
                        Some(false) => return Some(false),
                        None => return None,
                        Some(true) => {}
                    }
                }
                match super::loop_iterable::loop_iterable_enters(
                    iterable,
                    row,
                    constants,
                    owner,
                    owner_source,
                    self.line,
                ) {
                    // Provably empty iterable: execution reaches the line after the loop.
                    Some(false) => Some(false),
                    // Entering (or maybe entering) does not prove an inner return/break ran.
                    Some(true) | None => None,
                }
            }
            ExitKind::Match { subject, cases } => {
                if !owner.parameters.iter().any(|p| p.name == *subject) {
                    return None;
                }
                if match_subject_used_before(owner_source, owner.start_line, self.line, subject) {
                    return None;
                }
                if cases.iter().any(|(pattern, ..)| {
                    matches!(pattern, Pattern::MatchMapping(_))
                }) {
                    return None;
                }
                let value = row_subject(owner, subject, self.line, row, constants, owner_source)?;
                let builtins = builtin_classes_intact(owner, owner_source);
                let mut may_leave = false;
                let mut may_pass = false;
                let mut taken = false;
                for (pattern, _, guard, leaves, _, _) in cases {
                    let matched = pattern_matches(pattern, &value, owner_source, builtins);
                    if matched == Some(false) {
                        continue;
                    }
                    let mut case_applies = matched == Some(true);
                    let mut guard_unproven = false;
                    if case_applies && let Some(guard_text) = guard {
                        match substitute_match_guard(pattern, subject, guard_text, &value) {
                            None => {
                                guard_unproven = true;
                                case_applies = false;
                            }
                            Some(guard_text) => match super::condition_holds(
                                &guard_text,
                                self.line,
                                row,
                                constants,
                                owner_source,
                                owner.start_line,
                            ) {
                                Some(false) => continue,
                                Some(true) => {}
                                None => {
                                    guard_unproven = true;
                                    case_applies = false;
                                }
                            },
                        }
                    }
                    if case_applies {
                        if *leaves {
                            may_leave = true;
                        } else {
                            may_pass = true;
                        }
                        taken = true;
                        break;
                    }
                    if matched.is_none() || (guard_unproven && matched == Some(true)) {
                        if *leaves {
                            may_leave = true;
                        } else {
                            may_pass = true;
                        }
                    }
                }
                // No case certainly taken: the row may fall past them all.
                may_pass |= !taken;
                match (may_leave, may_pass) {
                    (true, false) => Some(true),
                    (false, _) => Some(false),
                    (true, true) => None,
                }
            }
        }
    }
}

fn pattern_matches(
    pattern: &Pattern,
    value: &RowSubject,
    source: &str,
    builtins: bool,
) -> Option<bool> {
    let text = |expr: &Expr| source.get(std::ops::Range::<usize>::from(expr.range()));
    match pattern {
        // `case _:` and `case name:` take anything; `pat as name` is `pat`.
        Pattern::MatchAs(as_pattern) => match &as_pattern.pattern {
            None => Some(true),
            Some(inner) => pattern_matches(inner, value, source, builtins),
        },
        Pattern::MatchOr(or_pattern) => {
            let mut unknown = false;
            for alternative in &or_pattern.patterns {
                match pattern_matches(alternative, value, source, builtins) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(false)
        }
        Pattern::MatchSingleton(singleton) => {
            let RowSubject::Scalar(value) = value else {
                return Some(false);
            };
            let spelled = match singleton.value {
                ast::Constant::None => "None",
                ast::Constant::Bool(true) => "True",
                ast::Constant::Bool(false) => "False",
                _ => return None,
            };
            Some(value == spelled)
        }
        Pattern::MatchValue(literal) => {
            let literal = literal_value(text(&literal.value)?)?;
            scalar_kind(&literal)?;
            match value {
                RowSubject::Scalar(value) => compare_literal_values(value, "==", &literal),
                RowSubject::Sequence(_) => Some(false),
            }
        }
        Pattern::MatchSequence(sequence) => {
            let RowSubject::Sequence(elements) = value else {
                // A `str` never matches a sequence pattern, and no other
                // scalar literal is a sequence.
                return Some(false);
            };
            let star = sequence
                .patterns
                .iter()
                .position(|p| matches!(p, Pattern::MatchStar(_)));
            let fixed = sequence.patterns.len() - usize::from(star.is_some());
            if elements.len() < fixed || (star.is_none() && elements.len() != fixed) {
                return Some(false);
            }
            let head = star.unwrap_or(sequence.patterns.len());
            let tail = sequence.patterns.len() - head - usize::from(star.is_some());
            let pairs = sequence.patterns[..head]
                .iter()
                .zip(&elements[..head])
                .chain(
                    sequence.patterns[sequence.patterns.len() - tail..]
                        .iter()
                        .zip(&elements[elements.len() - tail..]),
                );
            let mut unknown = false;
            for (pattern, element) in pairs {
                let element = RowSubject::Scalar(element.clone());
                match pattern_matches(pattern, &element, source, builtins) {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => unknown = true,
                }
            }
            (!unknown).then_some(true)
        }
        Pattern::MatchClass(class) => {
            if !builtins || !class.patterns.is_empty() || !class.kwd_patterns.is_empty() {
                return None;
            }
            let RowSubject::Scalar(value) = value else {
                return None;
            };
            let kind = scalar_kind(value)?;
            match text(&class.cls)? {
                "int" => Some(matches!(kind, ScalarKind::Int | ScalarKind::Bool)),
                "float" => Some(kind == ScalarKind::Float),
                "str" => Some(kind == ScalarKind::Str),
                "bool" => Some(kind == ScalarKind::Bool),
                _ => None,
            }
        }
        Pattern::MatchMapping(_) => None,
        Pattern::MatchStar(_) => None,
    }
}

fn substitute_match_guard(
    pattern: &Pattern,
    subject: &str,
    guard: &str,
    value: &RowSubject,
) -> Option<String> {
    let RowSubject::Scalar(scalar) = value else {
        return None;
    };
    let capture = match_capture_name(pattern);
    let mut allowed = std::collections::HashSet::new();
    allowed.insert(subject);
    if let Some(name) = capture {
        allowed.insert(name);
    }
    let Mod::Expression(expression) = parse(guard, Mode::Expression, "<guard>").ok()? else {
        return None;
    };
    let mut names = Vec::new();
    expr_guard_names(expression.body.as_ref(), &mut names);
    if names.iter().any(|name| !allowed.contains(name.as_str())) {
        return None;
    }
    let mut replacements = Vec::new();
    if let Some(name) = capture {
        replacements.push((name, scalar.as_str()));
    }
    if capture != Some(subject) {
        replacements.push((subject, scalar.as_str()));
    }
    Some(super::super::caplog_text::replace_identifiers(
        guard,
        &replacements,
    ))
}

fn expr_guard_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Attribute(attribute) => expr_guard_names(&attribute.value, out),
        Expr::BoolOp(boolean) => {
            for value in &boolean.values {
                expr_guard_names(value, out);
            }
        }
        Expr::BinOp(binary) => {
            expr_guard_names(&binary.left, out);
            expr_guard_names(&binary.right, out);
        }
        Expr::UnaryOp(unary) => expr_guard_names(&unary.operand, out),
        Expr::Compare(compare) => {
            expr_guard_names(&compare.left, out);
            for comparator in &compare.comparators {
                expr_guard_names(comparator, out);
            }
        }
        Expr::Call(call) => {
            expr_guard_names(&call.func, out);
            for argument in &call.args {
                expr_guard_names(argument, out);
            }
            for keyword in &call.keywords {
                expr_guard_names(&keyword.value, out);
            }
        }
        Expr::Subscript(subscript) => {
            expr_guard_names(&subscript.value, out);
            expr_guard_names(&subscript.slice, out);
        }
        Expr::IfExp(ifexp) => {
            expr_guard_names(&ifexp.test, out);
            expr_guard_names(&ifexp.body, out);
            expr_guard_names(&ifexp.orelse, out);
        }
        _ => {}
    }
}

fn match_capture_name(pattern: &Pattern) -> Option<&str> {
    match pattern {
        Pattern::MatchAs(as_pattern) => {
            as_pattern
                .name
                .as_ref()
                .map(|name| name.as_str())
                .or_else(|| {
                    as_pattern
                        .pattern
                        .as_ref()
                        .and_then(|inner| match_capture_name(inner))
                })
        }
        _ => None,
    }
}

fn match_subject_used_before(
    owner_source: &str,
    owner_start: usize,
    match_line: usize,
    subject: &str,
) -> bool {
    let body_start = super::def_header_end(owner_source, owner_start, match_line.saturating_add(1))
        .unwrap_or(owner_start);
    let lines: Vec<&str> = owner_source.lines().collect();
    let end = match_line.min(lines.len());
    if body_start >= end {
        return false;
    }
    lines[body_start..end]
        .iter()
        .any(|line| mentions_identifier(line, subject))
}

/// The exits above 1-based `changed_line` within its innermost function.
/// Empty when the module does not parse.
pub(super) fn earlier_exits(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> EarlierExits {
    let mut found = EarlierExits::default();
    let Some(target) = first_code_offset(owner_source, changed_line) else {
        return found;
    };
    let Ok(module) = parse_module_shared(&owner.file, owner_source) else {
        return found;
    };
    let Mod::Module(module) = module.as_ref() else {
        return found;
    };
    descend(&module.body, target, owner_source, &mut found);
    found
}

/// Byte offset of the first non-blank character of 1-based `line`.
fn first_code_offset(source: &str, line: usize) -> Option<usize> {
    let mut offset = 0;
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let indent = text.len() - text.trim_start().len();
            return (!text.trim().is_empty()).then_some(offset + indent);
        }
        offset += text.len();
    }
    None
}

fn line_index_of(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

/// Walk down to the statement holding `target`, reading every earlier sibling
/// on the way.
fn descend(body: &[Stmt], target: usize, source: &str, found: &mut EarlierExits) {
    for statement in body {
        let range = std::ops::Range::<usize>::from(statement.range());
        if range.end <= target {
            read_exit(statement, source, found);
            continue;
        }
        if range.start > target {
            return;
        }
        match statement {
            // A nested scope starts over: an exit of the enclosing function
            // is not an exit of this one.
            Stmt::FunctionDef(def) => {
                *found = EarlierExits::default();
                descend(&def.body, target, source, found);
            }
            Stmt::AsyncFunctionDef(def) => {
                *found = EarlierExits::default();
                descend(&def.body, target, source, found);
            }
            Stmt::ClassDef(def) => {
                *found = EarlierExits::default();
                descend(&def.body, target, source, found);
            }
            Stmt::If(node) => {
                descend_if_inside(&node.body, target, source, found);
                descend_if_inside(&node.orelse, target, source, found);
            }
            Stmt::For(node) => {
                descend_if_inside(&node.body, target, source, found);
                descend_if_inside(&node.orelse, target, source, found);
            }
            Stmt::AsyncFor(node) => {
                descend_if_inside(&node.body, target, source, found);
                descend_if_inside(&node.orelse, target, source, found);
            }
            Stmt::While(node) => {
                descend_if_inside(&node.body, target, source, found);
                descend_if_inside(&node.orelse, target, source, found);
            }
            Stmt::With(node) => descend_if_inside(&node.body, target, source, found),
            Stmt::AsyncWith(node) => descend_if_inside(&node.body, target, source, found),
            Stmt::Try(node) => {
                descend_try(
                    &node.body,
                    &node.handlers,
                    [&node.orelse, &node.finalbody],
                    target,
                    source,
                    found,
                );
            }
            Stmt::TryStar(node) => {
                descend_try(
                    &node.body,
                    &node.handlers,
                    [&node.orelse, &node.finalbody],
                    target,
                    source,
                    found,
                );
            }
            Stmt::Match(node) => {
                let offset = usize::from(node.range().start());
                push_match_exit(node, source, offset, found);
                for case in &node.cases {
                    descend_if_inside(&case.body, target, source, found);
                }
            }
            _ => {}
        }
        return;
    }
}

/// [`descend`] into a block only when it holds `target`, so the exits of a
/// sibling block (the other arm) are not read.
fn descend_if_inside(body: &[Stmt], target: usize, source: &str, found: &mut EarlierExits) {
    let (Some(first), Some(last)) = (body.first(), body.last()) else {
        return;
    };
    if usize::from(first.range().start()) <= target && target < usize::from(last.range().end()) {
        descend(body, target, source, found);
    }
}

fn descend_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    rest: [&[Stmt]; 2],
    target: usize,
    source: &str,
    found: &mut EarlierExits,
) {
    descend_if_inside(body, target, source, found);
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        descend_if_inside(&handler.body, target, source, found);
    }
    for block in rest {
        descend_if_inside(block, target, source, found);
    }
}

/// What one earlier statement does to the flow past it.
fn read_exit(statement: &Stmt, source: &str, found: &mut EarlierExits) {
    let offset = usize::from(statement.range().start());
    if always_leaves(statement) {
        if found.always.is_none() {
            found.always = Some((keyword(statement), line_index_of(source, offset) + 1));
        }
        return;
    }
    let slice = |expr: &Expr| {
        source
            .get(std::ops::Range::<usize>::from(expr.range()))
            .filter(|text| !text.contains('\n'))
            .map(str::to_string)
    };
    match statement {
        // Each arm of the chain excludes its inputs while every arm above it
        // leaves too.
        Stmt::If(node) => {
            let mut arm = node;
            while constant_truth(&arm.test).is_none() && block_leaves(&arm.body) {
                if let Some(condition) = slice(&arm.test) {
                    found.conditional.push(EarlierExit {
                        line: line_index_of(source, usize::from(arm.range().start())),
                        kind: ExitKind::Condition(condition),
                    });
                }
                match arm.orelse.as_slice() {
                    [Stmt::If(next)] => arm = next,
                    _ => break,
                }
            }
            let guard = slice(&node.test).map(|text| text.to_string());
            collect_loop_exits_in_block(&node.body, source, found, guard.as_deref());
            collect_loop_exits_in_block(&node.orelse, source, found, None);
        }
        Stmt::While(node) => {
            if constant_truth(&node.test).is_none()
                && block_leaves(&node.body)
                && let Some(condition) = slice(&node.test)
            {
                found.conditional.push(EarlierExit {
                    line: line_index_of(source, offset),
                    kind: ExitKind::Condition(condition),
                });
            }
            collect_loop_exits_in_block(&node.body, source, found, None);
        }
        Stmt::For(node) => {
            read_loop(
                &node.target,
                &node.iter,
                &node.body,
                source,
                offset,
                found,
                None,
            );
        }
        Stmt::AsyncFor(node) => {
            read_loop(
                &node.target,
                &node.iter,
                &node.body,
                source,
                offset,
                found,
                None,
            );
        }
        Stmt::Match(node) => push_match_exit(node, source, offset, found),
        _ => {}
    }
}

fn push_match_exit(node: &ast::StmtMatch, source: &str, offset: usize, found: &mut EarlierExits) {
    if !node.cases.iter().any(|case| block_leaves(&case.body)) {
        return;
    }
    let slice = |expr: &Expr| {
        source
            .get(std::ops::Range::<usize>::from(expr.range()))
            .filter(|text| !text.contains('\n'))
            .map(str::to_string)
    };
    let Some(subject) = slice(&node.subject) else {
        return;
    };
    let cases = node
        .cases
        .iter()
        .map(|case| {
            let range = std::ops::Range::<usize>::from(case.pattern.range());
            let pattern_line =
                line_index_of(source, usize::from(case.pattern.range().start())).saturating_add(1);
            let body_first = case
                .body
                .first()
                .map(|stmt| line_index_of(source, usize::from(stmt.range().start())))
                .unwrap_or(pattern_line)
                .saturating_add(1);
            let case_first = pattern_line.min(body_first);
            let body_last = case
                .body
                .last()
                .map(|stmt| line_index_of(source, usize::from(stmt.range().end())))
                .unwrap_or(0)
                .saturating_add(1);
            (
                case.pattern.clone(),
                source.get(range).unwrap_or("_").to_string(),
                case.guard
                    .as_ref()
                    .and_then(|guard| slice(guard).map(|text| text.to_string())),
                block_leaves(&case.body),
                case_first,
                body_last,
            )
        })
        .collect();
    found.conditional.push(EarlierExit {
        line: line_index_of(source, offset),
        kind: ExitKind::Match { subject, cases },
    });
}

impl EarlierExit {
    /// When the changed line sits in a leaving `case` body, whether the row is
    /// shown not to run that arm: `Some(true)` excluded, `Some(false)` reaches
    /// it, `None` when evidence is insufficient or this exit does not apply.
    pub(super) fn match_arm_excludes_row(
        &self,
        changed_line: usize,
        owner: &PythonOwner,
        row: &CallRow,
        constants: &[PythonModuleConstant],
        owner_source: &str,
    ) -> Option<bool> {
        let ExitKind::Match { subject, cases } = &self.kind else {
            return None;
        };
        for (pattern, _, guard, leaves, body_first, body_last) in cases {
            if guard.is_none()
                || !*leaves
                || changed_line < *body_first
                || changed_line > *body_last
            {
                continue;
            }
            if !owner.parameters.iter().any(|p| p.name == *subject) {
                return None;
            }
            let value = row_subject(owner, subject, self.line, row, constants, owner_source)?;
            let builtins = builtin_classes_intact(owner, owner_source);
            let matched = pattern_matches(pattern, &value, owner_source, builtins);
            match matched {
                Some(false) => return Some(true),
                None => return None,
                Some(true) => {}
            }
            let guard_text = guard.as_ref()?;
            let spelled = substitute_match_guard(pattern, subject, guard_text, &value)?;
            match super::condition_holds(
                &spelled,
                self.line,
                row,
                constants,
                owner_source,
                owner.start_line,
            ) {
                Some(false) => return Some(true),
                Some(true) => return Some(false),
                None => return None,
            }
        }
        None
    }

    /// Whether the changed line sits in a leaving case body (guarded or not).
    pub(super) fn match_changed_line_inside_leaving_case(&self, changed_line: usize) -> bool {
        match &self.kind {
            ExitKind::Match { cases, .. } => {
                cases
                    .iter()
                    .any(|(_, _, _, leaves, body_first, body_last)| {
                        *leaves && changed_line >= *body_first && changed_line <= *body_last
                    })
            }
            _ => false,
        }
    }

    pub(super) fn match_guarded_arm_covers_changed_line(&self, changed_line: usize) -> bool {
        match &self.kind {
            ExitKind::Match { cases, .. } => {
                cases
                    .iter()
                    .any(|(_, _, guard, leaves, body_first, body_last)| {
                        guard.is_some()
                            && *leaves
                            && changed_line >= *body_first
                            && changed_line <= *body_last
                    })
            }
            _ => false,
        }
    }

    /// Whether the changed line sits in this `match` (case header or body).
    /// Passage through that same `match` is not an earlier exit that must be
    /// proved before the edit can run.
    pub(super) fn match_encloses_changed_line(&self, changed_line: usize) -> bool {
        match &self.kind {
            ExitKind::Match { cases, .. } => {
                cases.iter().any(|(_, _, _, _, case_first, body_last)| {
                    changed_line >= *case_first && changed_line <= *body_last
                })
            }
            _ => false,
        }
    }
}

fn enclosing_condition_holds(
    owner: &PythonOwner,
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> Option<bool> {
    let trimmed = condition.trim();
    if owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == trimmed)
    {
        if let Some(length) = row.lengths.get(trimmed) {
            return Some(*length > 0);
        }
        if let Some(elements) = row.elements.get(trimmed) {
            return Some(!elements.is_empty());
        }
        if let Some(binding) = row.bindings.get(trimmed) {
            return match binding.value.as_str() {
                "None" | "False" => Some(false),
                "True" => Some(true),
                "[]" | "()" | "{}" | "set()" | "list()" | "dict()" => Some(false),
                _ => None,
            };
        }
    }
    guard_condition_holds(
        owner,
        condition,
        condition_line,
        row,
        constants,
        owner_source,
    )
}

fn collect_loop_exits_in_block(
    body: &[Stmt],
    source: &str,
    found: &mut EarlierExits,
    enclosing_condition: Option<&str>,
) {
    for statement in body {
        match statement {
            Stmt::For(node) => {
                read_loop(
                    &node.target,
                    &node.iter,
                    &node.body,
                    source,
                    usize::from(node.range().start()),
                    found,
                    enclosing_condition.map(str::to_string),
                );
            }
            Stmt::AsyncFor(node) => {
                read_loop(
                    &node.target,
                    &node.iter,
                    &node.body,
                    source,
                    usize::from(node.range().start()),
                    found,
                    enclosing_condition.map(str::to_string),
                );
            }
            Stmt::While(node) if constant_truth(&node.test).is_none() => {
                collect_loop_exits_in_block(&node.body, source, found, None);
            }
            Stmt::If(node) => {
                let guard = source
                    .get(std::ops::Range::<usize>::from(node.test.range()))
                    .filter(|text| !text.contains('\n'))
                    .map(str::to_string);
                collect_loop_exits_in_block(&node.body, source, found, guard.as_deref());
                collect_loop_exits_in_block(&node.orelse, source, found, None);
            }
            Stmt::With(node) => collect_loop_exits_in_block(&node.body, source, found, None),
            Stmt::AsyncWith(node) => collect_loop_exits_in_block(&node.body, source, found, None),
            Stmt::Try(node) => {
                collect_loop_exits_in_block(&node.body, source, found, None);
                collect_loop_exits_in_block(&node.orelse, source, found, None);
                collect_loop_exits_in_block(&node.finalbody, source, found, None);
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_loop_exits_in_block(&handler.body, source, found, None);
                }
            }
            Stmt::TryStar(node) => {
                collect_loop_exits_in_block(&node.body, source, found, None);
                collect_loop_exits_in_block(&node.finalbody, source, found, None);
            }
            _ => {}
        }
    }
}

fn read_loop(
    target: &Expr,
    iter: &Expr,
    body: &[Stmt],
    source: &str,
    offset: usize,
    found: &mut EarlierExits,
    enclosing_condition: Option<String>,
) {
    // An empty literal display never enters the body.
    if !body_may_leave_function(body) || literal_length(iter) == Some(0) {
        return;
    }
    let text = |expr: &Expr| {
        source
            .get(std::ops::Range::<usize>::from(expr.range()))
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
    found.conditional.push(EarlierExit {
        line: line_index_of(source, offset),
        kind: ExitKind::Loop {
            target: text(target),
            iterable: text(iter),
            name: match iter {
                Expr::Name(name) => Some(name.id.to_string()),
                _ => None,
            },
            enclosing_condition,
        },
    });
}

/// The element count of a list or tuple display without unpacking.
fn literal_length(expr: &Expr) -> Option<usize> {
    let elements = match expr {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return None,
    };
    (!elements.iter().any(|e| matches!(e, Expr::Starred(_)))).then_some(elements.len())
}

fn keyword(statement: &Stmt) -> &'static str {
    match statement {
        Stmt::Return(_) => "return",
        Stmt::Raise(_) => "raise",
        Stmt::If(_) => "if",
        Stmt::For(_) | Stmt::AsyncFor(_) => "for",
        Stmt::While(_) => "while",
        Stmt::Try(_) | Stmt::TryStar(_) => "try",
        Stmt::Match(_) => "match",
        _ => "earlier",
    }
}

/// Whether no input continues past `statement`.
fn always_leaves(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::If(node) => match constant_truth(&node.test) {
            Some(true) => block_leaves(&node.body),
            Some(false) => block_leaves(&node.orelse),
            None => block_leaves(&node.body) && block_leaves(&node.orelse),
        },
        Stmt::While(node) => constant_truth(&node.test) == Some(true) && !has_jump(&node.body),
        Stmt::For(node) => {
            literal_length(&node.iter).is_some_and(|length| length > 0) && block_leaves(&node.body)
        }
        Stmt::Try(node) => try_leaves(&node.body, &node.handlers) || block_leaves(&node.finalbody),
        Stmt::Match(node) => {
            node.cases.iter().all(|case| block_leaves(&case.body))
                && node.cases.iter().any(|case| {
                    case.guard.is_none()
                        && matches!(&case.pattern, Pattern::MatchAs(p) if p.pattern.is_none())
                })
        }
        _ => false,
    }
}

/// A body that leaves and whose every handler leaves; or a body that opens
/// with `raise NAME` whose handler for `NAME`, and each one before it, leaves.
fn try_leaves(body: &[Stmt], handlers: &[ast::ExceptHandler]) -> bool {
    if !block_leaves(body) {
        return false;
    }
    let raised = match body.first() {
        Some(Stmt::Raise(raise)) => raise.exc.as_deref().and_then(|exc| match exc {
            Expr::Call(call) => name_of(&call.func),
            other => name_of(other),
        }),
        _ => None,
    };
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        if !block_leaves(&handler.body) {
            return false;
        }
        if raised.is_some() && handler.type_.as_deref().and_then(name_of) == raised {
            return true;
        }
    }
    true
}

fn name_of(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        _ => None,
    }
}

/// Whether some execution path in `body` may hit `return` / `raise` before the
/// block ends (a conditional or nested return still counts).
fn body_may_leave_function(body: &[Stmt]) -> bool {
    body.iter().any(stmt_may_leave_function)
}

fn stmt_may_leave_function(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::If(node) => {
            stmt_may_leave_in_block(&node.body) || stmt_may_leave_in_block(&node.orelse)
        }
        Stmt::For(node) => stmt_may_leave_in_block(&node.body),
        Stmt::AsyncFor(node) => stmt_may_leave_in_block(&node.body),
        Stmt::While(node) => stmt_may_leave_in_block(&node.body),
        Stmt::With(node) => stmt_may_leave_in_block(&node.body),
        Stmt::AsyncWith(node) => stmt_may_leave_in_block(&node.body),
        Stmt::Try(node) => {
            stmt_may_leave_in_block(&node.body)
                || stmt_may_leave_in_block(&node.orelse)
                || stmt_may_leave_in_block(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    stmt_may_leave_in_block(&handler.body)
                })
        }
        Stmt::TryStar(node) => {
            stmt_may_leave_in_block(&node.body) || stmt_may_leave_in_block(&node.finalbody)
        }
        Stmt::Match(node) => node
            .cases
            .iter()
            .any(|case| stmt_may_leave_in_block(&case.body)),
        _ => false,
    }
}

fn stmt_may_leave_in_block(body: &[Stmt]) -> bool {
    body.iter().any(stmt_may_leave_function)
}

/// Whether no input runs past the end of `body`.
fn block_leaves(body: &[Stmt]) -> bool {
    for statement in body {
        if always_leaves(statement) {
            return true;
        }
        // A `break` or `continue` above the exit can skip it.
        if has_jump(std::slice::from_ref(statement)) {
            return false;
        }
    }
    false
}

/// Whether `body` holds a `break` or `continue` of the enclosing loop.
fn has_jump(body: &[Stmt]) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::If(node) => has_jump(&node.body) || has_jump(&node.orelse),
        // A nested loop owns the jumps of its body, not of its `else`.
        Stmt::For(node) => has_jump(&node.orelse),
        Stmt::AsyncFor(node) => has_jump(&node.orelse),
        Stmt::While(node) => has_jump(&node.orelse),
        Stmt::With(node) => has_jump(&node.body),
        Stmt::AsyncWith(node) => has_jump(&node.body),
        Stmt::Try(node) => {
            has_jump(&node.body)
                || has_jump(&node.orelse)
                || has_jump(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    has_jump(&handler.body)
                })
        }
        Stmt::TryStar(node) => has_jump(&node.body) || has_jump(&node.finalbody),
        Stmt::Match(node) => node.cases.iter().any(|case| has_jump(&case.body)),
        _ => false,
    })
}
