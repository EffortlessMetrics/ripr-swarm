//! RIPR-SPEC-0096 example 2: decide a changed `let` returned unmodified.
//!
//! `binding_return` already names the whole-binding flow and refuses a
//! reassignment, shadow, intervening use or computed tail. This module takes
//! the next step only for that whole-binding shape: the owner's return *is*
//! the initializer, so a related test that compares the owner call to a
//! literal can be evaluated under the old initializer and the new one. A
//! same-file unique helper whose body is one arithmetic expression is inlined
//! once; anything else stays unread.
//!
//! #17430: a binding that is exactly one element of a tuple-literal tail
//! (`(high, low)`) is read too. The owner's return is the tuple of its
//! elements; every other element must be a parameter, a literal, a same-file
//! byte-string table read through an index, or an earlier single-line
//! `let` in the function block, and the diff must leave every other line of
//! the owner and every table it reads unchanged. That shape is evaluated in
//! the extended grammar of `const_flow::expr`.
//!
//! #17825: a binding that is exactly one field value of a struct-literal
//! tail (`Pair { high, low }`) is read the same way, when the struct is a
//! same-file `#[derive(PartialEq)]` struct of integer, `bool` and `&str`
//! fields and the test sits where the file's own items are in scope. A
//! `&[u8; N]` parameter is a byte table the test passes: a byte string or a
//! same-file table named in the call.
//!
//! Nothing here approximates. A transform tail, a rebound binding, a
//! preceding early exit, a foreign same-name import, a renamed binding, a
//! non-literal expectation or an unreadable helper ends in `None`, and the
//! caller keeps `static_unknown`.

use self::aggregate::{name_redeclared, struct_declaration, test_reads_file_items};
use super::call_identity::free_fn_declarations_in_macro_bodies;
use super::const_flow::expr::{
    Expr, Machine, Reader, Ty, Value, inline_helpers, parse_assertion, parse_assertion_extended,
    parse_expression, parse_expression_extended, parse_fn_header, parse_fn_header_extended,
    parse_reader,
};
use super::const_flow::{mentions_call, module_scopes};
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{
    FunctionImplContext, FunctionSourceRole, FunctionSummary, OracleFact,
};
use crate::analysis::language::{changed_let_binding, mask_rust_comments_and_strings};
use crate::analysis::probes::{
    ReturnFlowKind, resolve_changed_binding_return, struct_literal_fields, tuple_literal_elements,
};
use crate::analysis::rust_index::{RustIndex, TestSummary, find_file_facts};
use crate::analysis::syntax::unraw_identifier;
use crate::domain::Probe;
use std::collections::{BTreeMap, BTreeSet};

/// Related tests that call the owner themselves, evaluated per owner. Past
/// it the flow is unread rather than sampled. A test that reaches the owner
/// only through another function is set aside and not counted (#17825).
const TEST_LIMIT: usize = 8;

/// What evaluating the related tests under the old and new initializer showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum BindingReturnFlow {
    /// A related assertion holds on the old initializer and fails on the new.
    Discriminated(BindingReturnFlowDetail),
    /// Every related assertion holds on both initializers.
    Indistinguishable(BindingReturnFlowDetail),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct BindingReturnFlowDetail {
    pub binding: String,
    pub owner: String,
    pub old_init: String,
    pub new_init: String,
    pub test: String,
    pub assertion: String,
    pub old_result: String,
    pub new_result: String,
    pub tests_evaluated: usize,
    /// The binding is one element of a tuple-literal tail (#17430).
    pub tuple_element: bool,
    /// The binding is one field value of a struct-literal tail (#17825).
    pub struct_field: bool,
}

/// Same-file `fn` declarations with `name`, indexed and inside `macro_rules!`
/// bodies (`fn r#name` counts as `name`, #19605).
pub(in crate::analysis) fn same_file_functions_named(
    source: &str,
    functions: impl IntoIterator<Item = impl AsRef<str>>,
    name: &str,
) -> usize {
    let plain = unraw_identifier(name);
    let indexed = functions
        .into_iter()
        .filter(|function| unraw_identifier(function.as_ref()) == plain)
        .count();
    indexed + free_fn_declarations_in_macro_bodies(source, plain)
}

/// What the tuple-element reading (#17430) needs beyond the owner: the
/// owner file's text, for its byte-string tables, and the changed file, to
/// show that the diff changed nothing else the tuple reads.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct TupleFlowContext<'a> {
    pub file_source: &'a str,
    pub changed_file: &'a ChangedFile,
}

/// Evaluate the whole-binding return, or `None` when any part of it is
/// unreadable. `functions_named` counts same-file functions so a helper or
/// owner whose name is shared is not the function the test's call reaches.
#[allow(
    clippy::too_many_arguments,
    reason = "the owner, its tests and helpers, the import context, the #17430 tuple context and the #18859 execution admission"
)]
pub(in crate::analysis) fn evaluate_binding_return_flow(
    probe: &Probe,
    owner: &FunctionSummary,
    helpers: &[&FunctionSummary],
    tests: &[&TestSummary],
    functions_named: &dyn Fn(&str) -> usize,
    import_sources: &[&str],
    crate_names: &BTreeSet<String>,
    tuple_context: Option<TupleFlowContext<'_>>,
    assertion_runs: &dyn Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<BindingReturnFlow> {
    if !matches!(owner.impl_context, FunctionImplContext::Free)
        || functions_named(&owner.name) != 1
        || tests.is_empty()
    {
        return None;
    }
    let flow = evaluated_binding_return(probe, owner)?;
    let tuple_element = flow.kind == ReturnFlowKind::TupleElement;
    let struct_field = flow.kind == ReturnFlowKind::StructField;
    // Both aggregate tails are read in the extended grammar.
    let aggregate = tuple_element || struct_field;
    let (header_name, params) = if aggregate {
        parse_fn_header_extended(&owner.body)?
    } else {
        parse_fn_header(&owner.body)?
    };
    if unraw_identifier(&header_name) != unraw_identifier(&owner.name) {
        return None;
    }
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    if preceding_early_exit(&owner.body, offset) {
        return None;
    }
    let old_init = initializer_text(probe.before.as_deref()?, &flow.binding)?;
    let new_init = flow.initializer.as_str();
    if old_init == new_init {
        return None;
    }
    let helper_readers = helper_readers(owner, helpers, functions_named)?;
    let mut aggregate_return = None;
    let (old_body, new_body) = if aggregate {
        let context = tuple_context?;
        let old_init = parse_expression_extended(old_init)?;
        let new_init = parse_expression_extended(new_init)?;
        let tuple = AggregateReturn::read(probe, owner, &params, &flow, context)?;
        let bodies = (
            inline_helpers(&tuple.with_element(old_init)?, &helper_readers)?,
            inline_helpers(&tuple.with_element(new_init)?, &helper_readers)?,
        );
        aggregate_return = Some((tuple, context));
        bodies
    } else {
        (
            inline_helpers(&parse_expression(old_init)?, &helper_readers)?,
            inline_helpers(&parse_expression(new_init)?, &helper_readers)?,
        )
    };
    let before = Reader::from_parts(owner.name.clone(), params.clone(), old_body)?;
    let after = Reader::from_parts(owner.name.clone(), params, new_body)?;
    let dummy = Value::Int(0);
    let dummy_ty = Ty::Int {
        min: i64::MIN,
        max: i64::MAX,
    };
    let before_readers = [before];
    let after_readers = [after];
    let before_machine = Machine {
        readers: &before_readers,
        constant: "",
        constant_ty: dummy_ty,
        constant_value: &dummy,
    };
    let after_machine = Machine {
        readers: &after_readers,
        constant: "",
        constant_ty: dummy_ty,
        constant_value: &dummy,
    };
    let owner_name = owner.name.as_str();
    if import_sources
        .iter()
        .any(|src| super::reveal::file_imports_foreign_callee_name(src, owner_name, crate_names))
    {
        return None;
    }

    let mut first_seen: Option<BindingReturnFlowDetail> = None;
    let mut failing: Option<BindingReturnFlowDetail> = None;
    // Tests that reach the owner only through another function (#17825).
    let mut indirect = 0usize;
    for (tests_seen, test) in (1usize..).zip(tests) {
        if super::reveal::file_imports_foreign_callee_name(&test.body, owner_name, crate_names) {
            return None;
        }
        let mut evaluated = 0usize;
        let mut calls_evaluated = 0usize;
        for oracle in &test.assertions {
            if !mentions_call(&oracle.text, owner_name) {
                continue;
            }
            // #18859: an assertion that never runs (an uncalled closure, a
            // literal-false block, after a `return`, a `should_panic` test)
            // cannot notice either initializer, so it is not evaluated as a
            // pin. The flow stays unread rather than reading the other
            // assertions as the whole test.
            if !assertion_runs(test, oracle) {
                return None;
            }
            let assertion = if aggregate {
                parse_assertion_extended(&oracle.text)?
            } else {
                parse_assertion(&oracle.text)?
            };
            let names = assertion.call_names();
            if !assertion.has_literal_expectation()
                || names.is_empty()
                || !names.iter().all(|name| name == owner_name)
            {
                return None;
            }
            // The expectation is judged as written; only then may a same-file
            // table the test names stand for its bytes.
            let assertion = match &aggregate_return {
                Some((aggregate, context)) => {
                    aggregate.assertion_in_test(assertion, owner, test, *context)?
                }
                None => assertion,
            };
            if !before_machine.holds(&assertion)? {
                return None;
            }
            evaluated += 1;
            calls_evaluated += names.len();
            let detail = BindingReturnFlowDetail {
                binding: flow.binding.clone(),
                owner: owner.name.clone(),
                old_init: old_init.to_string(),
                new_init: new_init.to_string(),
                test: test.name.clone(),
                assertion: oracle.text.split_whitespace().collect::<Vec<_>>().join(" "),
                old_result: before_machine
                    .call_result(&assertion)
                    .map(|value| value.render())
                    .unwrap_or_default(),
                new_result: after_machine
                    .call_result(&assertion)
                    .map(|value| value.render())
                    .unwrap_or_default(),
                tests_evaluated: 0,
                tuple_element,
                struct_field,
            };
            if first_seen.is_none() {
                first_seen = Some(detail.clone());
            }
            if !after_machine.holds(&assertion)? && failing.is_none() {
                failing = Some(detail);
            }
        }
        let body_calls = test
            .body_calls()
            .filter(|call| call.name == owner.name)
            .count();
        // A test that never calls the owner itself is not read. It cannot
        // undo another test's failing assertion, so it is set aside; it does
        // keep the flow from being called indistinguishable below.
        if evaluated == 0 && body_calls == 0 {
            indirect += 1;
            continue;
        }
        if evaluated == 0 || body_calls != calls_evaluated || tests_seen - indirect > TEST_LIMIT {
            return None;
        }
    }
    let detail = |detail: BindingReturnFlowDetail| BindingReturnFlowDetail {
        tests_evaluated: tests.len() - indirect,
        ..detail
    };
    match (failing, first_seen) {
        (Some(failing), _) => Some(BindingReturnFlow::Discriminated(detail(failing))),
        (None, Some(first)) if indirect == 0 => {
            Some(BindingReturnFlow::Indistinguishable(detail(first)))
        }
        _ => None,
    }
}

/// #18859: the shared RIPR-SPEC-0197 execution and macro-binding admission
/// for a plain returned-value equality, the same one the tier flow reads.
/// An assertion in an uncalled closure, a literal-false block, after a
/// `return`, in a `should_panic` or ignored test, or behind a shadowed macro
/// is refused.
pub(in crate::analysis) fn binding_return_assertion_runs(
    syntax: &super::OwnerPinSyntax,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> bool {
    syntax.admits_tier_return_assertion(test, assertion, index)
}

/// Same-file unique free helpers whose bodies are one value-closed expression.
pub(in crate::analysis) fn same_file_binding_helpers<'a>(
    owner: &'a FunctionSummary,
    index: &'a RustIndex,
) -> Option<Vec<&'a FunctionSummary>> {
    let facts = find_file_facts(index, &owner.file)?;
    // Counted once: a count per candidate walked every function of the file
    // for every other function, for every changed owner (#11738).
    let mut name_counts: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    for function in facts.functions.iter() {
        *name_counts
            .entry(unraw_identifier(&function.name))
            .or_default() += 1;
    }
    let named = |name: &str| {
        name_counts
            .get(unraw_identifier(name))
            .copied()
            .unwrap_or(0)
    };
    if named(&owner.name) != 1 {
        return None;
    }
    let mut helpers = Vec::new();
    // One scope table for the file, not one per candidate helper (#13577).
    let scopes = module_scopes(&facts.source);
    for function in facts.functions.iter() {
        if unraw_identifier(&function.name) == unraw_identifier(&owner.name)
            || function.source_role != FunctionSourceRole::Production
            || !matches!(function.impl_context, FunctionImplContext::Free)
            || !scopes.shares(owner.start_line, &[function.start_line])
        {
            continue;
        }
        if named(&function.name) != 1 {
            return None;
        }
        helpers.push(function);
    }
    Some(helpers)
}

/// The relation this module evaluates: the whole binding, one element of a
/// tuple-literal tail, or one field of a struct-literal tail. A range-bound
/// flow stays disclosure only.
fn evaluated_binding_return(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<crate::analysis::probes::ChangedBindingReturnFlow> {
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    let line = owner.body.lines().nth(offset)?;
    let (binding, initializer) = changed_let_binding(line)?;
    let flow = resolve_changed_binding_return(
        binding,
        initializer,
        owner.body.as_str(),
        owner.start_line,
        probe.location.line,
    )?;
    matches!(
        flow.kind,
        ReturnFlowKind::Whole | ReturnFlowKind::TupleElement | ReturnFlowKind::StructField
    )
    .then_some(flow)
}

fn initializer_text<'a>(line: &'a str, expected_binding: &str) -> Option<&'a str> {
    let (binding, init) = changed_let_binding(line)?;
    (binding == expected_binding).then_some(init)
}

/// `return`, `?`, or `break` on a line before the changed `let`. The
/// whole-binding relation still holds for the tail path; credit does not,
/// because this evaluator treats every owner call as the initializer.
fn preceding_early_exit(body: &str, changed_offset: usize) -> bool {
    mask_rust_comments_and_strings(body)
        .lines()
        .take(changed_offset)
        .any(|line| {
            let trimmed = line.trim();
            contains_ident(trimmed, "return")
                || contains_ident(trimmed, "break")
                || trimmed.contains('?')
        })
}

fn contains_ident(text: &str, ident: &str) -> bool {
    text.split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
        .any(|part| part == ident)
}

/// The owner's tuple-literal or struct-literal tail with the changed
/// binding's element left open, every other element already read.
struct AggregateReturn {
    elements: Vec<Option<Expr>>,
    /// The struct's name and, element by element, each field's name and
    /// declared type; `None` for a tuple.
    structure: Option<(String, Vec<(String, Ty)>)>,
    /// (name, bytes, declaration line).
    tables: Vec<(String, Expr, usize)>,
}

impl AggregateReturn {
    fn read(
        probe: &Probe,
        owner: &FunctionSummary,
        params: &[(String, Ty)],
        flow: &crate::analysis::probes::ChangedBindingReturnFlow,
        context: TupleFlowContext<'_>,
    ) -> Option<Self> {
        let changed_line = probe.location.line;
        let owner_lines = owner.start_line..=owner.end_line;
        let changed = context.changed_file;
        // The old owner is the new one with only the changed line swapped:
        // nothing else in it may differ.
        if changed
            .added_lines
            .iter()
            .any(|line| owner_lines.contains(&line.line) && line.line != changed_line)
            || changed.removed_lines.iter().any(|line| {
                owner_lines.contains(&line.new_side_line) && line.new_side_line != changed_line
            })
        {
            return None;
        }
        let masked = mask_rust_comments_and_strings(&owner.body);
        let block_lets = block_lets(&masked)?;
        let param_names: BTreeSet<&str> = params.iter().map(|(name, _)| name.as_str()).collect();
        // A block-level `let` that rebinds a parameter changes what the
        // parameter's name means below it.
        if block_lets
            .iter()
            .any(|(pattern, _)| param_names.iter().any(|name| contains_ident(pattern, name)))
        {
            return None;
        }
        let tables = byte_tables(context.file_source, owner, changed)?;
        let (elements, structure) = if flow.kind == ReturnFlowKind::StructField {
            let (name, fields) = struct_literal_fields(&flow.return_expression)?;
            let declared = struct_declaration(context.file_source, name, changed)?;
            // Every declared field is written exactly once, as Rust requires
            // of a literal with no functional update.
            let mut typed = Vec::with_capacity(fields.len());
            for (field, _) in &fields {
                let ty = declared
                    .iter()
                    .find(|(declared_field, _)| declared_field == field)
                    .map(|(_, ty)| *ty)?;
                typed.push(((*field).to_string(), ty));
            }
            if typed.len() != declared.len() {
                return None;
            }
            let values = fields.iter().map(|(_, value)| *value).collect();
            (values, Some((name.to_string(), typed)))
        } else {
            (tuple_literal_elements(&flow.return_expression)?, None)
        };
        let mut read = Vec::with_capacity(elements.len());
        for element in elements {
            if element == flow.binding {
                read.push(None);
                continue;
            }
            let expr = if let Some(init) = single_let_initializer(&block_lets, element) {
                // A `let` element reads only parameters and tables.
                if !param_names.contains(element) {
                    parse_expression_extended(init)?
                } else {
                    return None;
                }
            } else {
                parse_expression_extended(element)?
            };
            read.push(Some(expr));
        }
        if read.iter().filter(|element| element.is_none()).count() != 1 {
            return None;
        }
        Some(Self {
            elements: read,
            structure,
            tables,
        })
    }

    /// The owner's return with the changed binding's initializer in its
    /// element, every table name replaced by its bytes.
    fn with_element(&self, changed: Expr) -> Option<Expr> {
        let tables: BTreeMap<&str, &Expr> = self
            .tables
            .iter()
            .map(|(name, expr, _)| (name.as_str(), expr))
            .collect();
        let elements = self
            .elements
            .iter()
            .map(|element| element.as_ref().unwrap_or(&changed).substitute(&tables));
        match &self.structure {
            Some((name, fields)) => Expr::structure(
                name.clone(),
                fields
                    .iter()
                    .zip(elements)
                    .map(|((field, ty), value)| (field.clone(), value, Some(*ty)))
                    .collect(),
            ),
            None => Some(Expr::Tuple(elements.collect())),
        }
    }

    /// The assertion as the test's scope reads it. A test in the owner's
    /// file, at the top level or in a direct child module that glob-imports
    /// its parent, names the file's own items: a byte table it passes stands
    /// for its bytes there. A struct flow is read nowhere else, because the
    /// expected literal's type name must be the owner's struct. `None` when
    /// the struct flow's test is anywhere else.
    fn assertion_in_test(
        &self,
        assertion: super::const_flow::expr::Assertion,
        owner: &FunctionSummary,
        test: &TestSummary,
        context: TupleFlowContext<'_>,
    ) -> Option<super::const_flow::expr::Assertion> {
        let reads_file_items =
            test.file == owner.file && test_reads_file_items(context.file_source, test.start_line);
        if !reads_file_items {
            return self.structure.is_none().then_some(assertion);
        }
        let masked = mask_rust_comments_and_strings(context.file_source);
        let tables: BTreeMap<&str, &Expr> = self
            .tables
            .iter()
            .filter(|(name, _, line)| !name_redeclared(&masked, name, *line))
            .map(|(name, expr, _)| (name.as_str(), expr))
            .collect();
        Some(assertion.substitute(&tables))
    }
}

/// Every `let` statement directly in the function block, as (pattern text,
/// initializer text when it is a plain single-line `let NAME = INIT;`).
/// `None` when the block's braces do not balance.
fn block_lets(masked_body: &str) -> Option<Vec<(String, Option<String>)>> {
    let mut lets = Vec::new();
    let mut depth = 0isize;
    for line in masked_body.lines() {
        let trimmed = line.trim();
        if depth == 1
            && let Some(rest) = trimmed.strip_prefix("let ")
        {
            let (pattern, init) = match rest.split_once('=') {
                Some((pattern, init)) => (pattern.trim(), Some(init.trim())),
                None => (rest.trim_end_matches(';').trim(), None),
            };
            let simple = init
                .and_then(|init| init.strip_suffix(';'))
                .filter(|init| {
                    is_plain_identifier(pattern)
                        && !init.contains(';')
                        && init.matches('(').count() == init.matches(')').count()
                        && init.matches('[').count() == init.matches(']').count()
                        && !init.contains('{')
                })
                .map(|init| init.trim().to_string());
            lets.push((pattern.to_string(), simple));
        }
        depth += isize::try_from(line.matches('{').count()).ok()?;
        depth -= isize::try_from(line.matches('}').count()).ok()?;
        if depth < 0 {
            return None;
        }
    }
    (depth == 0).then_some(lets)
}

/// The initializer of the one block-level `let` that binds `name`, when it is
/// a plain single-line `let NAME = INIT;` and no other block-level `let`
/// pattern mentions the name.
fn single_let_initializer<'a>(lets: &'a [(String, Option<String>)], name: &str) -> Option<&'a str> {
    let mut binding = lets
        .iter()
        .filter(|(pattern, _)| contains_ident(pattern, name));
    let (_, init) = binding.next()?;
    if binding.next().is_some() {
        return None;
    }
    init.as_deref()
}

fn is_plain_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && text != "mut"
}

/// The file-level `const NAME: &[u8; N] = b"..";` tables a top-level owner
/// can read, as byte-string literals. `None` when the owner is not a
/// top-level item, or a table line is changed by the diff; a name declared
/// twice, or also bound inside the owner, is left out.
fn byte_tables(
    source: &str,
    owner: &FunctionSummary,
    changed: &ChangedFile,
) -> Option<Vec<(String, Expr, usize)>> {
    let owner_line = source.lines().nth(owner.start_line.checked_sub(1)?)?;
    if owner_line.starts_with(char::is_whitespace) {
        return None;
    }
    let mut declared: BTreeMap<String, Vec<(usize, Option<Expr>)>> = BTreeMap::new();
    for (offset, line) in source.lines().enumerate() {
        let item = line
            .strip_prefix("pub ")
            .unwrap_or(line)
            .strip_prefix("const ")
            .or_else(|| line.strip_prefix("static "))
            .or_else(|| line.strip_prefix("pub static "));
        let Some(item) = item else {
            continue;
        };
        let Some((name, rest)) = item.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !is_plain_identifier(name) {
            continue;
        }
        let table = rest.split_once('=').and_then(|(ty, init)| {
            let ty: String = ty.chars().filter(|ch| !ch.is_whitespace()).collect();
            let is_byte_array = ty
                .strip_prefix("&[u8;")
                .or_else(|| ty.strip_prefix("&'static[u8;"))
                .and_then(|len| len.strip_suffix(']'))
                .is_some_and(|len| !len.is_empty() && len.chars().all(|ch| ch.is_ascii_digit()));
            let init = init.trim().strip_suffix(';')?.trim();
            (is_byte_array && init.starts_with("b\""))
                .then(|| parse_expression_extended(init))
                .flatten()
                .filter(|expr| matches!(expr, Expr::Literal(Value::Bytes(_))))
        });
        declared
            .entry(name.to_string())
            .or_default()
            .push((offset + 1, table));
    }
    let masked_owner = mask_rust_comments_and_strings(&owner.body);
    let mut tables = Vec::new();
    for (name, declarations) in declared {
        let [(line, Some(expr))] = declarations.as_slice() else {
            continue;
        };
        if changed
            .added_lines
            .iter()
            .any(|changed_line| changed_line.line == *line)
            || changed
                .removed_lines
                .iter()
                .any(|changed_line| changed_line.new_side_line == *line)
        {
            return None;
        }
        // A local item or binding of the same name hides the table.
        if masked_owner.lines().any(|owner_line| {
            let trimmed = owner_line.trim_start();
            (trimmed.starts_with("let ")
                || trimmed.starts_with("const ")
                || trimmed.starts_with("static "))
                && contains_ident(trimmed.split('=').next().unwrap_or(trimmed), &name)
        }) {
            continue;
        }
        tables.push((name, expr.clone(), *line));
    }
    Some(tables)
}

fn helper_readers(
    owner: &FunctionSummary,
    helpers: &[&FunctionSummary],
    functions_named: &dyn Fn(&str) -> usize,
) -> Option<BTreeMap<String, Reader>> {
    let mut readers = BTreeMap::new();
    for helper in helpers {
        if unraw_identifier(&helper.name) == unraw_identifier(&owner.name)
            || functions_named(&helper.name) != 1
        {
            return None;
        }
        if !matches!(helper.impl_context, FunctionImplContext::Free) {
            return None;
        }
        let Some(reader) = parse_reader(&helper.body).filter(Reader::is_value_closed) else {
            continue;
        };
        if reader.name != helper.name {
            return None;
        }
        if readers.insert(helper.name.clone(), reader).is_some() {
            return None;
        }
    }
    Some(readers)
}

mod aggregate;

#[cfg(test)]
mod tests;
