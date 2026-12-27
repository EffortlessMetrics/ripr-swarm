//! RIPR-SPEC-0240: a line an outcome-checking test always runs is not a gap.
//!
//! A private helper's line often runs under a test that only names a public
//! caller. ripr finds no test calling the helper, so the finding reads as a
//! certain gap, although the test runs the line on every pass and compares
//! what the caller returned. Whether the comparison would notice the change
//! is a value ripr does not follow, so the honest class is unknown.
//!
//! A lost link alone is no reason to withhold a gap: most real gaps also sit
//! behind a caller (#21212). This rule therefore needs every step shown from
//! syntax, and any step it cannot show keeps the gap:
//!
//! - the changed line always runs when its owner runs: no branch, match arm,
//!   loop body, closure, lazy operand or async block encloses it, and no
//!   `return` or `?` precedes it. A bare assertion is left out: on inputs that
//!   pass, it changes no outcome;
//! - each caller, up to the test, calls the next function from such a
//!   position, and the call resolves to that function by identity, not by
//!   name alone;
//! - the test, which may be a property in the file's own quickcheck or
//!   proptest macro (see `property_tests`), is not ignored, expects no panic, and holds an exact assertion
//!   that always runs and reads the outcome of that call: the call itself, a
//!   binding made from it, or the value it was called on or handed `&mut`.
//!
//! Nothing is credited.

use super::super::call_identity::{bare_owner_call_settles_on_owner, text_calls_only_owner};
use super::super::gap_admission::{is_ignored, withhold_gap};
use super::super::related_tests::method_call_site_resolves_to_type_in;
use super::super::reveal::{contains_as_whole_word, flattened_use_paths};
use super::property_tests::wrapped_property_tests;
use super::{MAX_TRANSITIVE_DEPTH, TransitiveReachIndex, transitive_reach_limit_kind};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, TestFact};
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::domain::{
    ExposureClass, Finding, LIMITATION_UNFOLLOWED_OUTCOME_EDGE, OracleStrength, ProbeFamily,
    RelationReason, StageState, StaticLimitKind,
};
use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode, TextRange, TextSize, TokenAtOffset, ast,
    ast::{HasAttrs, HasGenericArgs, HasLoopBody, HasName},
};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

/// Callers visited per owner before the search gives up.
const CALLER_LIMIT: usize = 200;

/// Std macros whose operands always run, in order, where the macro stands.
const EAGER_MACROS: [&str; 9] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "format",
    "vec",
];

/// A test that always runs a function, with the calls that lead there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct AlwaysRunWitness {
    test_name: String,
    test_file: PathBuf,
    test_line: usize,
    /// Function names from the one the test calls down to the owner.
    path: Vec<String>,
}

/// Rewrite a gap on a line an outcome-checking test always runs through the
/// owner's callers to `static_unknown`. Returns `true` when rewritten.
pub(in crate::analysis) fn withhold_always_run_gap(
    finding: &mut Finding,
    reach: &TransitiveReachIndex<'_>,
) -> bool {
    if !matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    )
        // A changed comparison asks for an input at its boundary, which
        // running the line does not supply.
        || finding.probe.family == ProbeFamily::Predicate
        // A test that calls the owner itself is judged by its own assertion.
        || (finding.ripr.reach.state == StageState::Yes
            && finding.related_tests.iter().any(|test| {
                test.relation_reason == Some(RelationReason::DirectOwnerCall)
            }))
        || !matches!(
            finding.static_limit_kind,
            None | Some(
                StaticLimitKind::RustTransitiveReachUnresolved
                    | StaticLimitKind::RustIntegrationPublicApiPathUnresolved
            )
        )
    {
        return false;
    }
    let line = finding.probe.location.line;
    let Some(owner) = finding.probe.owner.as_ref().and_then(|id| {
        reach.index.functions().iter().find(|function| {
            function.id == *id && (function.start_line..=function.end_line).contains(&line)
        })
    }) else {
        return false;
    };
    if owner.source_role.is_evidence_role() {
        return false;
    }
    let Some(changed) = Body::parse(&owner.body)
        .and_then(|body| body.always_run_statement(line - owner.start_line))
        .filter(|changed| !is_guard(changed))
    else {
        return false;
    };
    let Some(witness) = reach.always_run_witness(owner, &changed) else {
        return false;
    };
    let test = format!(
        "`{}` ({}:{})",
        witness.test_name,
        witness.test_file.display().to_string().replace('\\', "/"),
        witness.test_line
    );
    let next_step = format!(
        "{test} runs this line every time, through {}, and compares the outcome. ripr does not follow the changed value that far, so it does not report a gap. Check that the test fails when this line is wrong; add a test only if it does not.",
        witness
            .path
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(" then ")
    );
    withhold_gap(
        finding,
        transitive_reach_limit_kind(&witness.test_file),
        LIMITATION_UNFOLLOWED_OUTCOME_EDGE,
        next_step,
        &[test],
    );
    true
}

impl TransitiveReachIndex<'_> {
    /// The nearest test that always runs `owner` through a caller and checks
    /// that caller's outcome exactly, for the changed statement `changed`.
    /// Memoized: every probe of one changed statement asks again, and the
    /// answer depends only on the index.
    fn always_run_witness(
        &self,
        owner: &FunctionSummary,
        changed: &str,
    ) -> Option<AlwaysRunWitness> {
        let key = (owner.id.0.clone(), changed.to_string());
        let lock = || {
            self.always_run
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(known) = lock().get(&key) {
            return known.clone();
        }
        let found = self.search_always_run(owner, changed);
        lock().entry(key).or_insert(found).clone()
    }

    fn search_always_run(
        &self,
        owner: &FunctionSummary,
        changed: &str,
    ) -> Option<AlwaysRunWitness> {
        let graph = self.graph();
        let mut seen: HashSet<&str> = HashSet::from([owner.id.0.as_str()]);
        let mut frontier: Vec<(&FunctionSummary, Vec<String>)> =
            vec![(owner, vec![owner.name.clone()])];
        for _ in 0..=MAX_TRANSITIVE_DEPTH {
            let mut next = Vec::new();
            for (callee, path) in frontier {
                if !self.is_only_definition(callee) {
                    continue;
                }
                let indexed = graph
                    .tests_calling_any(&HashSet::from([callee.name.as_str()]))
                    .into_iter()
                    .map(|test_index| (graph.all_tests[test_index], Pass::Test));
                let properties = self
                    .property_tests
                    .get_or_init(|| wrapped_property_tests(self.index))
                    .iter()
                    .map(|test| (test, Pass::Property));
                if let Some((test, _)) = indexed
                    .chain(properties)
                    .find(|(test, pass)| self.test_checks_outcome(test, callee, changed, *pass))
                {
                    return Some(AlwaysRunWitness {
                        test_name: test.name.clone(),
                        test_file: test.file.clone(),
                        test_line: test.start_line,
                        path,
                    });
                }
                let callers = graph
                    .callers
                    .get(callee.name.as_str())
                    .into_iter()
                    .flatten()
                    .filter_map(|name| graph.by_name.get(name))
                    .flatten();
                for caller in callers {
                    if seen.len() >= CALLER_LIMIT {
                        break;
                    }
                    if seen.contains(caller.id.0.as_str())
                        || !self.function_always_calls(caller, callee)
                    {
                        continue;
                    }
                    seen.insert(caller.id.0.as_str());
                    let mut longer = vec![caller.name.clone()];
                    longer.extend(path.iter().cloned());
                    next.push((*caller, longer));
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        None
    }

    /// Whether no other production function may answer a call that settles on
    /// `callee`: another free function of the name, or another method of the
    /// name on a type spelled the same. A trait's own default method is not a
    /// rival: every call site here names or types the receiver.
    fn is_only_definition(&self, callee: &FunctionSummary) -> bool {
        self.graph()
            .by_name
            .get(callee.name.as_str())
            .into_iter()
            .flatten()
            .filter(|other| match (&callee.impl_context, &other.impl_context) {
                (
                    FunctionImplContext::Impl { self_type },
                    FunctionImplContext::Impl { self_type: own },
                ) => self_type == own,
                (FunctionImplContext::Free, FunctionImplContext::Free) => true,
                _ => false,
            })
            .count()
            == 1
            && callee.impl_context != FunctionImplContext::Unknown
            && !matches!(
                callee.item.container,
                FunctionContainer::Unknown
                    | FunctionContainer::Local
                    | FunctionContainer::Trait { .. }
            )
    }

    fn function_always_calls(&self, caller: &FunctionSummary, callee: &FunctionSummary) -> bool {
        if caller.source_role.is_evidence_role() {
            return false;
        }
        let context = as_test(caller);
        let caller_type = match &caller.impl_context {
            FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
            _ => None,
        };
        let masked = mask_comments_and_strings(&caller.body);
        let sites: Vec<usize> = call_sites(&masked, &callee.name)
            .filter(|&at| self.site_calls(&context, caller_type, &masked, at, callee))
            .collect();
        !sites.is_empty()
            && Body::parse(&caller.body).is_some_and(|body| {
                sites
                    .iter()
                    .any(|&at| body.always_runs(at, Pass::Production))
            })
    }

    /// Whether the call at byte `at` of `caller` runs `callee` and nothing else.
    fn site_calls(
        &self,
        caller: &TestSummary,
        caller_type: Option<&str>,
        masked: &str,
        at: usize,
        callee: &FunctionSummary,
    ) -> bool {
        let before = &masked[..at];
        let FunctionImplContext::Impl { self_type } = &callee.impl_context else {
            if before.ends_with('.') || before.trim_end().ends_with("fn") {
                return false;
            }
            if before.ends_with("::") {
                return text_calls_only_owner(
                    self.index,
                    callee,
                    caller,
                    spelled(masked, at, &callee.name),
                );
            }
            return !caller.nested_fn_names.contains(&callee.name)
                && !caller
                    .let_bindings
                    .iter()
                    .any(|binding| binding.name == callee.name)
                && (caller.file == callee.file
                    || bare_owner_call_settles_on_owner(self.index, callee, caller)
                    || self.imports_from_workspace(caller, &callee.name));
        };
        let own_type = caller_type == Some(self_type.as_str());
        if before.ends_with("Self::") {
            return own_type;
        }
        if let Some(receiver) = before.strip_suffix('.') {
            if !callee.item.has_self_param {
                return false;
            }
            let start = receiver
                .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.'))
                .map_or(0, |index| {
                    index + receiver[index..].chars().next().map_or(1, char::len_utf8)
                });
            let mut segments = receiver[start..].split('.');
            if segments.next() == Some("self") {
                return caller_type
                    .map(str::to_string)
                    .and_then(|own| {
                        segments.try_fold(own, |holder, field| {
                            self.field_type(&caller.file, &holder, field)
                        })
                    })
                    .is_some_and(|found| found == *self_type);
            }
        }
        method_call_site_resolves_to_type_in(caller, masked, at, &callee.name, self_type)
    }

    /// Whether the caller's file imports `name` by a path that starts neither
    /// in std nor in a dependency outside the workspace. The one workspace
    /// function of that name is then what the import binds.
    fn imports_from_workspace(&self, caller: &TestSummary, name: &str) -> bool {
        let Some(facts) = self.index.files().get(&caller.file) else {
            return false;
        };
        let foreign = self
            .index
            .member_crates
            .foreign_dependency_names(&caller.file);
        let imports = flattened_use_paths(facts.data().source.as_ref());
        let mut named = imports
            .iter()
            .filter(|import| {
                import.alias.as_deref().map_or_else(
                    || import.path.rsplit("::").next() == Some(name),
                    |alias| alias == name,
                )
            })
            .peekable();
        named.peek().is_some()
            && named.all(|import| {
                let first = import.path.split("::").next().unwrap_or("");
                import.alias.is_none()
                    && import.path.contains("::")
                    && !matches!(first, "" | "std" | "core" | "alloc")
                    && !foreign.declared.contains(first)
                    && !foreign.foreign.contains(first)
            })
    }

    /// The outermost type name of `field` in `struct holder`, behind `&` and
    /// `Box`. The struct is the one in `file`, or the one other file that
    /// declares the name. Configured twins must agree on the field's type.
    fn field_type(&self, file: &Path, holder: &str, field: &str) -> Option<String> {
        let declared = |path: &Path| {
            let facts = self.index.files().get(path)?;
            let source = facts.data().source.as_ref();
            contains_as_whole_word(source, holder)
                .then(|| struct_field_types(source, holder, field))
                .filter(|types| !types.is_empty())
        };
        let types = declared(file).or_else(|| {
            let mut others = self
                .index
                .files()
                .iter()
                .filter_map(|(path, _)| declared(path));
            let only = others.next()?;
            others.next().is_none().then_some(only)
        })?;
        let mut types = types.into_iter();
        let first = types.next()??;
        types
            .all(|other| other.as_ref() == Some(&first))
            .then_some(first)
    }

    fn test_checks_outcome(
        &self,
        test: &TestFact,
        entry: &FunctionSummary,
        changed: &str,
        pass: Pass,
    ) -> bool {
        if is_ignored(test)
            || test
                .attrs
                .iter()
                .any(|attr| attr.contains("should_panic") || attr.contains("cfg"))
        {
            return false;
        }
        let masked = mask_comments_and_strings(&test.body);
        let sites: Vec<usize> = call_sites(&masked, &entry.name)
            .filter(|&at| self.site_calls(test, None, &masked, at, entry))
            .collect();
        if sites.is_empty() {
            return false;
        }
        let Some(body) = Body::parse(&test.body) else {
            return false;
        };
        sites
            .into_iter()
            .filter(|&at| body.always_runs(at, pass))
            .any(|at| {
                let carriers = body.outcome_carriers(at, changed);
                test.assertions.iter().any(|assertion| {
                    assertion.strength == OracleStrength::Strong
                        && assertion.line >= test.start_line
                        && body
                            .line_start(assertion.line - test.start_line)
                            .is_some_and(|line_at| {
                                let Some(range) = body.statement_range(line_at) else {
                                    return false;
                                };
                                let text = &masked[range.clone()];
                                body.always_runs(line_at, pass)
                                    && if range.contains(&at) {
                                        reads_whole(after_call(&masked[at..]), changed)
                                    } else {
                                        line_at > at
                                            && carriers
                                                .iter()
                                                .any(|name| reads_outcome(text, name, changed))
                                    }
                            })
                })
            })
    }
}

/// For each `struct holder` in `source`, the outermost type name of `field`,
/// or `None` where the struct has no such field or its type has no name.
fn struct_field_types(source: &str, holder: &str, field: &str) -> Vec<Option<String>> {
    SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|item| item.name().is_some_and(|name| name.text() == holder))
        .map(|item| {
            let ty = match item.field_list()? {
                ast::FieldList::RecordFieldList(fields) => fields
                    .fields()
                    .find(|declared| declared.name().is_some_and(|name| name.text() == field))?
                    .ty(),
                ast::FieldList::TupleFieldList(fields) => {
                    fields.fields().nth(field.parse().ok()?)?.ty()
                }
            }?;
            pointee_name(ty)
        })
        .collect()
}

/// The last path segment of a type, read through `&` and `Box`.
fn pointee_name(ty: ast::Type) -> Option<String> {
    match ty {
        ast::Type::RefType(reference) => pointee_name(reference.ty()?),
        ast::Type::ParenType(inner) => pointee_name(inner.ty()?),
        ast::Type::PathType(path) => {
            let segment = path.path()?.segment()?;
            let name = segment.name_ref()?.text().to_string();
            if name != "Box" {
                return Some(name);
            }
            let ast::GenericArg::TypeArg(inner) =
                segment.generic_arg_list()?.generic_args().next()?
            else {
                return None;
            };
            pointee_name(inner.ty()?)
        }
        _ => None,
    }
}

/// Whether a statement is a bare `assert..(..)` or `assert..!(..)` call. On
/// inputs that pass it changes no outcome, so running it shows nothing.
fn is_guard(statement: &str) -> bool {
    let end = statement.find(['(', '!']).unwrap_or(statement.len());
    let name = statement[..end].rsplit("::").next().unwrap_or("").trim();
    name.starts_with("assert") || name.starts_with("debug_assert")
}

/// Byte offsets of each `name(` or `name::<..>(` in masked text.
fn call_sites<'t>(masked: &'t str, name: &'t str) -> impl Iterator<Item = usize> + 't {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices(name).filter_map(move |(at, _)| {
        let after = &masked[at + name.len()..];
        (!masked[..at].ends_with(is_word)
            && (after.trim_start().starts_with('(') || after.starts_with("::<")))
        .then_some(at)
    })
}

/// Whether `text` reads `name` whole, through a method, or through a field
/// that the changed statement names. A test of `out.count` says nothing about
/// a line that sets `out.price`.
fn reads_outcome(text: &str, name: &str, changed: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let after = &text[at + name.len()..];
        !text[..at].ends_with(|ch: char| is_word(ch) || ch == '.')
            && !after.starts_with(is_word)
            && reads_whole(after, changed)
    })
}

/// Whether the value that `after` follows is read without a field projection
/// the changed statement does not name.
fn reads_whole(after: &str, changed: &str) -> bool {
    let after = after.trim_start();
    let Some(member) = after
        .strip_prefix('.')
        .filter(|rest| !rest.starts_with('.'))
    else {
        return true;
    };
    let member = member.trim_start();
    let end = member
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(member.len());
    let rest = member[end..].trim_start();
    rest.starts_with('(')
        || rest.starts_with("::")
        || contains_as_whole_word(changed, &member[..end])
}

/// What follows the closing parenthesis of the call `text` starts with.
fn after_call(text: &str) -> &str {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth <= 1 => return &text[at + 1..],
            ')' => depth -= 1,
            _ => {}
        }
    }
    ""
}

/// The path call at `at` with its qualifier, the text the identity reader takes.
fn spelled<'t>(masked: &'t str, at: usize, name: &str) -> &'t str {
    let start = masked[..at]
        .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == ':'))
        .map_or(0, |index| {
            index + masked[index..].chars().next().map_or(1, char::len_utf8)
        });
    let open = masked[at + name.len()..]
        .find('(')
        .map_or(masked.len(), |offset| at + name.len() + offset + 1);
    &masked[start..open]
}

fn as_test(caller: &FunctionSummary) -> TestSummary {
    TestSummary {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    }
}

/// What a run of a body that ended well shows about its early exits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Nothing: a caller may take any of them.
    Production,
    /// A passing test took no `?`, and a loop over a list it wrote ran.
    Test,
    /// As `Test`, and the framework runs the body on many inputs, so a guard
    /// that returns on some of them does not keep the rest from running.
    Property,
}

impl Pass {
    fn is_test(self) -> bool {
        self != Self::Production
    }
}

/// One parsed function: its masked text and its block.
struct Body {
    text: String,
    block: SyntaxNode,
}

impl Body {
    fn parse(text: &str) -> Option<Self> {
        let parsed = SourceFile::parse(text, Edition::CURRENT);
        let function = parsed.tree().syntax().children().find_map(ast::Fn::cast)?;
        Some(Self {
            text: mask_comments_and_strings(text),
            block: function.body()?.syntax().clone(),
        })
    }

    /// The byte offset of the first non-blank character of a body line.
    fn line_start(&self, line: usize) -> Option<usize> {
        let start: usize = self
            .text
            .split_inclusive('\n')
            .take(line)
            .map(str::len)
            .sum();
        let rest = self.text.get(start..)?;
        let text = rest.split('\n').next()?;
        (!text.trim().is_empty()).then(|| start + (text.len() - text.trim_start().len()))
    }

    /// The statement holding a body line that always runs, as masked text.
    fn always_run_statement(&self, line: usize) -> Option<String> {
        let at = self.line_start(line)?;
        let statement = self
            .always_runs(at, Pass::Production)
            .then(|| self.statement(at))??;
        Some(mask_comments_and_strings(&statement.text().to_string()))
    }

    /// Whether the code at byte `at` runs on every pass through the function
    /// that ends normally. `pass` says which earlier exits do not count.
    fn always_runs(&self, at: usize, pass: Pass) -> bool {
        let Ok(offset) = u32::try_from(at).map(TextSize::from) else {
            return false;
        };
        if !self.block.text_range().contains(offset) {
            return false;
        }
        let token = match self.block.token_at_offset(offset) {
            TokenAtOffset::Single(token) | TokenAtOffset::Between(_, token) => token,
            TokenAtOffset::None => return false,
        };
        // `else` and a leading `&&` start code that may be skipped.
        if matches!(
            token.kind(),
            SyntaxKind::ELSE_KW | SyntaxKind::AMP2 | SyntaxKind::PIPE2
        ) {
            return false;
        }
        let mut child: Option<SyntaxNode> = None;
        let mut node = token.parent();
        while let Some(current) = node {
            if current == self.block {
                return !self.may_leave_before(offset, pass);
            }
            if !admits(&current, child.as_ref(), &token.text_range(), pass, self) {
                return false;
            }
            node = current.parent();
            child = Some(current);
        }
        false
    }

    /// Whether a `return`, a `break` or a `?` outside every closure and nested
    /// item ends before `offset`.
    fn may_leave_before(&self, offset: TextSize, pass: Pass) -> bool {
        let mut stack = vec![self.block.clone()];
        while let Some(node) = stack.pop() {
            for child in node.children() {
                if child.text_range().start() >= offset
                    || ast::ClosureExpr::can_cast(child.kind())
                    || ast::Item::can_cast(child.kind()) && !ast::MacroCall::can_cast(child.kind())
                {
                    continue;
                }
                match child.kind() {
                    SyntaxKind::YIELD_EXPR => return true,
                    SyntaxKind::RETURN_EXPR if pass != Pass::Property => return true,
                    SyntaxKind::TRY_EXPR
                        if !pass.is_test() && child.text_range().end() <= offset =>
                    {
                        return true;
                    }
                    // A macro ripr does not know may hold a `return`.
                    SyntaxKind::TOKEN_TREE
                        if child
                            .descendants_with_tokens()
                            .any(|element| element.kind() == SyntaxKind::RETURN_KW) =>
                    {
                        return true;
                    }
                    _ => {}
                }
                stack.push(child);
            }
        }
        false
    }

    /// The statement or tail expression at `at`, directly below its block.
    fn statement(&self, at: usize) -> Option<SyntaxNode> {
        let offset = TextSize::from(u32::try_from(at).ok()?);
        if !self.block.text_range().contains(offset) {
            return None;
        }
        self.block
            .token_at_offset(offset)
            .right_biased()?
            .parent_ancestors()
            .take_while(|node| *node != self.block)
            .find(|node| {
                node.parent()
                    .is_some_and(|parent| ast::StmtList::can_cast(parent.kind()))
            })
    }

    fn statement_range(&self, at: usize) -> Option<std::ops::Range<usize>> {
        let range = self.statement(at)?.text_range();
        Some(range.start().into()..range.end().into())
    }

    /// Names that hold what the call at `at` produced or changed: the
    /// bindings of its `let`, the receiver it was called on, each `&mut`
    /// operand of its statement, and every later `let` that reads one.
    fn outcome_carriers(&self, at: usize, changed: &str) -> BTreeSet<String> {
        let mut carriers = BTreeSet::new();
        let Some(statement) = self.statement(at) else {
            return carriers;
        };
        if reads_whole(after_call(&self.text[at..]), changed) {
            carriers.extend(whole_binding(&statement));
        }
        carriers.extend(receiver_root(&self.text, at));
        for borrowed in statement
            .descendants()
            .filter_map(ast::RefExpr::cast)
            .filter(|borrow| borrow.mut_token().is_some())
            .filter_map(|borrow| borrow.expr())
        {
            if let ast::Expr::PathExpr(path) = borrowed {
                carriers.insert(path.syntax().text().to_string());
            }
        }
        let mut later = statement.next_sibling();
        while let Some(next) = later {
            // The pattern of `let sum = 7;` names `sum` without reading it.
            let read = ast::LetStmt::cast(next.clone())
                .and_then(|binding| binding.initializer())
                .map_or_else(|| next.clone(), |value| value.syntax().clone());
            let text = mask_comments_and_strings(&read.text().to_string());
            let names = bound_names(&next);
            if carriers
                .iter()
                .any(|name| reads_outcome(&text, name, changed))
            {
                carriers.extend(whole_binding(&next));
            } else {
                // A new binding of the name no longer holds the outcome.
                for name in names {
                    carriers.remove(&name);
                }
            }
            later = next.next_sibling();
        }
        carriers
    }
}

/// The one name a `let` binds its whole value to, also inside `Ok(..)` or
/// `Some(..)`. A pattern that splits the value or drops a part binds none.
fn whole_binding(statement: &SyntaxNode) -> Option<String> {
    let pattern = ast::LetStmt::cast(statement.clone())?.pat()?;
    let partial = pattern.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::WILDCARD_PAT
                | SyntaxKind::REST_PAT
                | SyntaxKind::TUPLE_PAT
                | SyntaxKind::RECORD_PAT
                | SyntaxKind::SLICE_PAT
        )
    });
    let mut names = bound_names(statement).into_iter();
    match (names.next(), names.next()) {
        (Some(only), None) if !partial => Some(only),
        _ => None,
    }
}

fn bound_names(statement: &SyntaxNode) -> Vec<String> {
    ast::LetStmt::cast(statement.clone())
        .and_then(|binding| binding.pat())
        .into_iter()
        .flat_map(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .collect::<Vec<_>>()
        })
        .filter_map(|name| name.name())
        .map(|name| name.text().to_string())
        .collect()
}

/// The local a method call at `at` starts from: `map` in `map.entry(1).or_insert(2)`.
fn receiver_root(text: &str, at: usize) -> Option<String> {
    let receiver = text.get(..at)?.strip_suffix('.')?;
    let start = receiver
        .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.'))
        .map_or(0, |index| {
            index + receiver[index..].chars().next().map_or(1, char::len_utf8)
        });
    let root = receiver[start..].split('.').next()?;
    (!root.is_empty()).then(|| root.to_string())
}

/// Whether running `node` always runs its part `child`.
fn admits(
    node: &SyntaxNode,
    child: Option<&SyntaxNode>,
    at: &TextRange,
    pass: Pass,
    body: &Body,
) -> bool {
    if ast::AnyHasAttrs::cast(node.clone()).is_some_and(|item| item.attrs().next().is_some()) {
        return false;
    }
    let is = |part: Option<SyntaxNode>| part.is_some() && part.as_ref() == child;
    match node.kind() {
        SyntaxKind::CLOSURE_EXPR
        | SyntaxKind::MATCH_ARM
        | SyntaxKind::MATCH_ARM_LIST
        | SyntaxKind::LOOP_EXPR
        | SyntaxKind::LET_ELSE => false,
        kind if ast::Item::can_cast(kind) && kind != SyntaxKind::MACRO_CALL => false,
        SyntaxKind::BLOCK_EXPR => ast::BlockExpr::cast(node.clone())
            .is_some_and(|block| block.modifier().is_none() || block.unsafe_token().is_some()),
        SyntaxKind::IF_EXPR => {
            ast::IfExpr::cast(node.clone())
                .is_some_and(|branch| is(branch.condition().map(|part| part.syntax().clone())))
                || child.is_none()
        }
        SyntaxKind::WHILE_EXPR => {
            ast::WhileExpr::cast(node.clone())
                .is_some_and(|repeat| is(repeat.condition().map(|part| part.syntax().clone())))
                || child.is_none()
        }
        SyntaxKind::FOR_EXPR => {
            child.is_none()
                || ast::ForExpr::cast(node.clone()).is_some_and(|repeat| {
                    is(repeat.iterable().map(|part| part.syntax().clone()))
                        || (pass.is_test()
                            && is(repeat.loop_body().map(|part| part.syntax().clone()))
                            && repeat
                                .iterable()
                                .is_some_and(|list| is_written_list(&list, body, true)))
                })
        }
        SyntaxKind::BIN_EXPR => ast::BinExpr::cast(node.clone()).is_some_and(|binary| {
            !matches!(binary.op_kind(), Some(ast::BinaryOp::LogicOp(_)))
                || !is(binary.rhs().map(|part| part.syntax().clone()))
        }),
        SyntaxKind::MACRO_CALL => ast::MacroCall::cast(node.clone())
            .is_some_and(|call| child.is_none() || operand_always_runs(&call, at)),
        _ => true,
    }
}

/// Whether the token at `at` is an eager operand of a std macro.
fn operand_always_runs(call: &ast::MacroCall, at: &TextRange) -> bool {
    if !call
        .path()
        .is_some_and(|path| EAGER_MACROS.contains(&path.syntax().text().to_string().as_str()))
    {
        return false;
    }
    let Some(tree) = call.token_tree() else {
        return false;
    };
    if at.start() == tree.syntax().text_range().start() {
        return true;
    }
    !tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .take_while(|token| token.text_range().start() < at.start())
        .any(|token| {
            matches!(
                token.kind(),
                SyntaxKind::PIPE
                    | SyntaxKind::PIPE2
                    | SyntaxKind::AMP2
                    | SyntaxKind::IF_KW
                    | SyntaxKind::MATCH_KW
                    | SyntaxKind::FOR_KW
                    | SyntaxKind::WHILE_KW
                    | SyntaxKind::LOOP_KW
                    | SyntaxKind::ASYNC_KW
            )
        })
}

/// A non-empty array written in place, or a local bound to one.
fn is_written_list(list: &ast::Expr, body: &Body, follow: bool) -> bool {
    match list {
        ast::Expr::ArrayExpr(array) => {
            array.semicolon_token().is_none() && array.exprs().next().is_some()
        }
        ast::Expr::RefExpr(borrow) => borrow
            .expr()
            .is_some_and(|inner| is_written_list(&inner, body, follow)),
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref()
                .is_some_and(|name| ["iter", "into_iter"].contains(&&*name.text()))
                && call
                    .receiver()
                    .is_some_and(|inner| is_written_list(&inner, body, follow))
        }
        ast::Expr::PathExpr(path) if follow => {
            let name = path.syntax().text().to_string();
            let mut bindings = body
                .block
                .descendants()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| bound_names(binding.syntax()).contains(&name));
            let (Some(only), None) = (bindings.next(), bindings.next()) else {
                return false;
            };
            only.initializer()
                .is_some_and(|value| is_written_list(&value, body, false))
        }
        _ => false,
    }
}
