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
use super::super::reveal::contains_as_whole_word;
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
    ast::{HasLoopBody, HasName},
};
use shape::FileShape;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

mod shape;

/// Callers visited per owner before the search gives up.
const CALLER_LIMIT: usize = 200;

/// Std macros whose operands always run, in order, where the macro stands.
/// The number is how many: what follows them in an assertion is its failure
/// message, which a passing assertion never builds.
const EAGER_MACROS: [(&str, usize); 11] = [
    ("assert", 1),
    ("assert_eq", 2),
    ("assert_matches", 2),
    ("assert_ne", 2),
    ("debug_assert", 1),
    ("debug_assert_eq", 2),
    ("debug_assert_ne", 2),
    ("dbg", usize::MAX),
    ("format", usize::MAX),
    ("prop_assert", 1),
    ("vec", usize::MAX),
];

/// Macros besides [`EAGER_MACROS`] that never leave the calling function on a
/// run that ends well. Any other macro may hold a `return`.
const STAYING_MACROS: [&str; 17] = [
    "debug",
    "eprint",
    "eprintln",
    "error",
    "format_args",
    "info",
    "matches",
    "panic",
    "print",
    "println",
    "prop_assert_eq",
    "prop_assert_ne",
    "todo",
    "trace",
    "unreachable",
    "write",
    "writeln",
];

/// How many calls and assertions of one function are read. Each is checked
/// against the whole body, and a table of thousands says no more than its start.
const SITE_LIMIT: usize = 64;

/// Answers this rule keeps for the whole run.
#[derive(Default)]
pub(super) struct Memo {
    /// Witness by owner id and changed statement.
    witnesses: Mutex<HashMap<(String, String), Option<AlwaysRunWitness>>>,
    /// Whether a caller always calls a callee, by their ids.
    calls: Mutex<HashMap<(String, String), bool>>,
    /// Whether a function is the only answer to its name, by id.
    sole: Mutex<HashMap<String, bool>>,
    shapes: Mutex<HashMap<PathBuf, Option<Arc<FileShape>>>>,
    /// Whether a type name is the workspace's own, by file, module and name.
    own_names: Mutex<HashMap<(PathBuf, Option<u32>, String), bool>>,
    /// Whether a file's tests may be left out of plain `cargo test`.
    gated_files: Mutex<HashMap<PathBuf, bool>>,
    /// Known macro names the workspace gives another macro.
    redefined: OnceLock<Vec<&'static str>>,
}

/// The memoized answer for `key`. No lock is held while it is computed.
fn remember<K: std::hash::Hash + Eq, V: Clone>(
    memo: &Mutex<HashMap<K, V>>,
    key: K,
    compute: impl FnOnce() -> V,
) -> V {
    let known = memo
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .cloned();
    known.unwrap_or_else(|| {
        let answer = compute();
        memo.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            .or_insert(answer)
            .clone()
    })
}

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
    let Some(changed) = reach
        .always_run_body(&owner.body)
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
        remember(
            &self.always_run.witnesses,
            (owner.id.0.clone(), changed.to_string()),
            || self.search_always_run(owner, changed),
        )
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
                if let Some((test, _)) = indexed.chain(properties).find(|(test, pass)| {
                    self.test_checks_outcome(test, callee, owner, changed, *pass)
                }) {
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
                        || !remember(
                            &self.always_run.calls,
                            (caller.id.0.clone(), callee.id.0.clone()),
                            || self.function_always_calls(caller, callee),
                        )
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

    /// Whether no other function may answer a call that settles on `callee`:
    /// another free function of the name, another method of the name on a type
    /// spelled the same, a second type of that spelling, or an import that
    /// renames something else to either.
    fn is_only_definition(&self, callee: &FunctionSummary) -> bool {
        if matches!(
            callee.item.container,
            FunctionContainer::Unknown | FunctionContainer::Local | FunctionContainer::Trait { .. }
        ) {
            return false;
        }
        remember(&self.always_run.sole, callee.id.0.clone(), || {
            let rivals = self
                .index
                .functions()
                .iter()
                .filter(|other| other.name == callee.name && other.id != callee.id)
                .any(|other| match (&callee.impl_context, &other.impl_context) {
                    (
                        FunctionImplContext::Impl { self_type },
                        FunctionImplContext::Impl { self_type: own },
                    ) => self_type == own,
                    (FunctionImplContext::Free, FunctionImplContext::Free) => true,
                    (FunctionImplContext::Impl { .. }, FunctionImplContext::Unknown) => {
                        is_blanket(&other.item.container)
                    }
                    _ => false,
                });
            !rivals
                && match &callee.impl_context {
                    FunctionImplContext::Impl { self_type } => {
                        self.is_one_type(self_type) && !self.is_import_alias(self_type)
                    }
                    FunctionImplContext::Free => !self.is_import_alias(&callee.name),
                    FunctionImplContext::Unknown => false,
                }
        })
    }

    fn always_run_body(&self, text: &str) -> Option<Body> {
        let redefined = self.always_run.redefined.get_or_init(|| {
            EAGER_MACROS
                .iter()
                .map(|(name, _)| *name)
                .chain(STAYING_MACROS)
                .filter(|name| {
                    self.graph().macro_definitions.contains_key(*name) || self.is_import_alias(name)
                })
                .collect()
        });
        Body::parse(text, redefined)
    }

    fn shape(&self, file: &Path) -> Option<Arc<FileShape>> {
        remember(&self.always_run.shapes, file.to_path_buf(), || {
            let facts = self.index.files().get(file)?;
            Some(Arc::new(FileShape::read(facts.data().source.as_ref())))
        })
    }

    /// The shapes of the files whose text holds `needle`.
    fn shapes_with(&self, needle: &str) -> Vec<(&Path, Arc<FileShape>)> {
        self.index
            .files()
            .iter()
            .filter(|(_, facts)| facts.data().source.contains(needle))
            .filter_map(|(path, _)| Some((path.as_path(), self.shape(path)?)))
            .collect()
    }

    /// Whether one module of the workspace declares a type `name`, once or as
    /// configured twins, and no other does.
    fn is_one_type(&self, name: &str) -> bool {
        let places: HashSet<(PathBuf, u32)> = ["struct ", "enum ", "union ", "trait ", "type "]
            .iter()
            .flat_map(|keyword| self.shapes_with(&format!("{keyword}{name}")))
            .flat_map(|(path, shape)| {
                shape
                    .type_modules(name)
                    .iter()
                    .map(|module| (path.to_path_buf(), *module))
                    .collect::<Vec<_>>()
            })
            .collect();
        places.len() == 1
    }

    /// Whether an import path in `file` starts neither in std nor in a
    /// dependency outside the workspace, nor leads through a name that the file
    /// binds to one: `use std::io::{self}; use io::Cursor;`.
    fn is_own_path(&self, file: &Path, path: &str) -> bool {
        let foreign = self.index.member_crates.foreign_dependency_names(file);
        let own = |path: &str| {
            let first = path.split("::").next().unwrap_or("");
            !matches!(first, "" | "std" | "core" | "alloc") && !foreign.foreign.contains(first)
        };
        let segments: Vec<&str> = path.split("::").collect();
        own(path)
            && self.shape(file).is_none_or(|shape| {
                shape
                    .imports
                    .iter()
                    .filter(|import| {
                        let last = import.path.trim_end_matches("::self").rsplit("::").next();
                        let bound = import.alias.as_deref().or(last);
                        bound.is_some_and(|bound| segments[..segments.len() - 1].contains(&bound))
                    })
                    .all(|import| own(&import.path))
            })
    }

    /// Whether an unqualified type `name` in a module of `file` is the
    /// workspace's own: the module declares it, or an import by name or a glob
    /// of the workspace's own supplies it. An import counts only where nothing
    /// else may supply the name: no prelude type, no other glob, and no std or
    /// dependency type that some file imports and may hand on.
    fn names_own_type(&self, file: &Path, module: Option<u32>, name: &str) -> bool {
        let key = (file.to_path_buf(), module, name.to_string());
        remember(&self.always_run.own_names, key, || {
            let Some(shape) = self.shape(file) else {
                return false;
            };
            if module.is_some_and(|module| shape.type_modules(name).contains(&module)) {
                return true;
            }
            if ["Box", "Option", "Result", "String", "Vec"].contains(&name) {
                return false;
            }
            let is_named = |path: &str| path.rsplit("::").next() == Some(name);
            let mut named = shape
                .imports
                .iter()
                .filter(|import| is_named(&import.path))
                .peekable();
            let by_name = named.peek().is_some();
            let mut globs = shape
                .imports
                .iter()
                .filter(|import| import.path.ends_with("::*"))
                .filter(|import| {
                    !import.path.ends_with("prelude::*") || self.is_own_path(file, &import.path)
                })
                .peekable();
            let settled = if by_name {
                named.all(|import| self.is_own_path(file, &import.path))
            } else {
                globs.peek().is_some() && globs.all(|import| self.is_own_path(file, &import.path))
            };
            settled
                && !self.index.files().iter().any(|(path, facts)| {
                    let source = facts.data().source.as_ref();
                    (source.contains(name) || source.contains("::*"))
                        && self.shape(path).is_none_or(|other| {
                            other.imports.iter().any(|import| {
                                let handed_on = import.path.ends_with("::*")
                                    && ["pub use ", "pub(crate) use ", "pub(super) use "]
                                        .iter()
                                        .any(|word| {
                                            source.contains(&format!("{word}{}", import.path))
                                        });
                                (is_named(&import.path) || handed_on)
                                    && !self.is_own_path(path, &import.path)
                            })
                        })
                })
        })
    }

    /// Whether some `use .. as name` binds the name to another item.
    fn is_import_alias(&self, name: &str) -> bool {
        self.shapes_with(&format!(" as {name}"))
            .iter()
            .any(|(_, shape)| {
                shape
                    .imports
                    .iter()
                    .any(|import| import.alias.as_deref() == Some(name))
            })
    }

    /// Whether a `cfg` other than `cfg(test)` may remove the test: on the
    /// test, around it, on its file, or on the `mod` item that loads the file.
    /// A manifest may also keep `cargo test` from running it.
    fn test_may_be_removed(&self, test: &TestFact) -> bool {
        self.shape(&test.file)
            .is_none_or(|shape| shape.may_be_removed(test.start_line))
            || remember(&self.always_run.gated_files, test.file.clone(), || {
                self.index.member_crates.may_skip_tests_of(&test.file)
                    || test.file.ancestors().any(|part| {
                        let stem = part.file_stem().and_then(|stem| stem.to_str());
                        stem.is_some_and(|stem| {
                            self.shapes_with(stem)
                                .iter()
                                .any(|(_, shape)| shape.gated_modules.contains(stem))
                        })
                    })
            })
    }

    /// Whether `name(..)` in the caller names the free function of that name
    /// in the caller's own file.
    fn same_file_call(&self, caller: &TestSummary, callee: &FunctionSummary) -> bool {
        let Some(shape) = self
            .shape(&caller.file)
            .filter(|_| caller.file == callee.file)
        else {
            return false;
        };
        if shape.may_generate(&callee.name) {
            return false;
        }
        let mut named = shape
            .imports
            .iter()
            .filter(|import| import.path.rsplit("::").next() == Some(callee.name.as_str()))
            .peekable();
        if named.peek().is_some() {
            return named.all(|import| {
                ["super::", "crate::", "self::"]
                    .iter()
                    .any(|root| import.path.starts_with(root))
            });
        }
        shape.same_module(caller.start_line, callee.start_line)
            || shape
                .imports
                .iter()
                .any(|import| import.path.ends_with("super::*"))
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
            .take(SITE_LIMIT)
            .filter(|&at| self.site_calls(&context, caller_type, &masked, at, callee))
            .collect();
        !sites.is_empty()
            && self.always_run_body(&caller.body).is_some_and(|body| {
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
        // A future runs nothing until it is awaited.
        if self
            .shape(&callee.file)
            .is_none_or(|shape| shape.is_async(callee.start_line))
            && !after_call(&masked[at..]).trim_start().starts_with(".await")
        {
            return false;
        }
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
                && patterns_of(&caller.body, &callee.name).is_empty()
                && (self.same_file_call(caller, callee)
                    || bare_owner_call_settles_on_owner(self.index, callee, caller)
                    || self.imports_from_workspace(caller, &callee.name));
        };
        // `struct W<C> { c: C }` holds no `C` of the file's own.
        if self
            .shape(&caller.file)
            .is_none_or(|shape| shape.is_type_parameter(self_type))
            || !self.names_own_type(
                &caller.file,
                self.shape(&caller.file)
                    .and_then(|shape| shape.module_of(caller.start_line)),
                self_type,
            )
        {
            return false;
        }
        let own_type = caller_type == Some(self_type.as_str());
        if is_self_path(before) {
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
        // `let (mut conn, rest) = conn.split();` gives `conn` a type that the
        // binding does not spell.
        receiver_root(masked, at).is_none_or(|root| {
            patterns_of(&caller.body, &root).iter().all(|pattern| {
                pattern.syntax().parent().is_some_and(|outer| {
                    ast::LetStmt::can_cast(outer.kind()) || ast::Param::can_cast(outer.kind())
                })
            })
        }) && method_call_site_resolves_to_type_in(caller, masked, at, &callee.name, self_type)
    }

    /// Whether the caller's file imports `name` by a path that starts neither
    /// in std nor in a dependency outside the workspace. The one workspace
    /// function of that name is then what the import binds.
    fn imports_from_workspace(&self, caller: &TestSummary, name: &str) -> bool {
        let Some(shape) = self.shape(&caller.file) else {
            return false;
        };
        let mut named = shape
            .imports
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
                import.alias.is_none()
                    && import.path.contains("::")
                    && self.is_own_path(&caller.file, &import.path)
            })
    }

    /// The outermost type name of `field` in `struct holder`, behind `&` and
    /// `Box`. The struct is the one in `file`, or the one other file that
    /// declares the name. Configured twins must agree on the field's type.
    fn field_type(&self, file: &Path, holder: &str, field: &str) -> Option<String> {
        let own = self.shape(file)?.field_types(holder, field);
        let (file, types) = if own.is_empty() {
            let mut others = self
                .shapes_with(&format!("struct {holder}"))
                .into_iter()
                .map(|(path, shape)| (path, shape.field_types(holder, field)))
                .filter(|(_, types)| !types.is_empty());
            let only = others.next()?;
            others.next().is_none().then_some(only)?
        } else {
            (file, own)
        };
        let (modules, types): (Vec<_>, Vec<_>) = types.into_iter().unzip();
        let mut types = types.into_iter();
        let first = types.next()??;
        (types.all(|other| other.as_ref() == Some(&first))
            && modules
                .into_iter()
                .all(|module| self.names_own_type(file, Some(module), &first)))
        .then_some(first)
    }

    fn test_checks_outcome(
        &self,
        test: &TestFact,
        entry: &FunctionSummary,
        owner: &FunctionSummary,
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
            .take(SITE_LIMIT)
            .filter(|&at| self.site_calls(test, None, &masked, at, entry))
            .collect();
        if sites.is_empty() || self.test_may_be_removed(test) {
            return false;
        }
        let Some(body) = self.always_run_body(&test.body) else {
            return false;
        };
        let compared: Vec<std::ops::Range<usize>> = test
            .assertions
            .iter()
            .filter(|assertion| {
                assertion.strength == OracleStrength::Strong && assertion.line >= test.start_line
            })
            .take(SITE_LIMIT)
            .flat_map(|assertion| body.compared_operands(assertion.line - test.start_line, pass))
            .collect();
        sites
            .into_iter()
            .filter(|&at| body.always_runs(at, pass))
            .any(|at| {
                let carriers = body.outcome_carriers(at, changed);
                let receiver = receiver_root(&masked, at);
                compared.iter().any(|operand| {
                    if operand.contains(&at) {
                        return reads_whole(after_call(&masked[at..]), changed);
                    }
                    operand.start > at
                        && carriers.iter().any(|name| {
                            outcome_reads(&masked[operand.clone()], name, changed).any(|offset| {
                                let read = operand.start + offset;
                                let after = &masked[read + name.len()..];
                                body.always_runs(read, pass)
                                    && body.names_carrier_of(at, read, name)
                                    && !(receiver.as_ref() == Some(name)
                                        && self.reads_other_fields(after, owner, changed))
                            })
                        })
                })
            })
    }

    /// Whether `.method(..)` after a receiver is a method of the owner's own
    /// type that reads only fields the changed statement does not name.
    fn reads_other_fields(&self, after: &str, owner: &FunctionSummary, changed: &str) -> bool {
        let Some(called) = after.trim_start().strip_prefix('.') else {
            return false;
        };
        let name = leading_word(called);
        let mut methods = self
            .index
            .functions()
            .iter()
            .filter(|method| method.name == name && method.impl_context == owner.impl_context);
        let (Some(method), None) = (methods.next(), methods.next()) else {
            return false;
        };
        let masked = mask_comments_and_strings(&method.body);
        let Some(touched) = self_fields(changed).filter(|fields| !fields.is_empty()) else {
            return false;
        };
        masked
            .find('{')
            .and_then(|open| self_fields(&masked[open..]))
            .is_some_and(|read| read.is_disjoint(&touched))
    }
}

/// Whether text ends with the path `Self::`, not with `MySelf::`.
fn is_self_path(before: &str) -> bool {
    before
        .strip_suffix("Self::")
        .is_some_and(|rest| !rest.ends_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
}

/// The patterns of a function that bind `name`: a parameter, a `let`, a loop,
/// an arm or a closure.
fn patterns_of(function: &str, name: &str) -> Vec<ast::IdentPat> {
    SourceFile::parse(function, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
        .collect()
}

/// Whether an impl is `impl<T> Trait for T`, which any type may answer with.
fn is_blanket(container: &FunctionContainer) -> bool {
    let FunctionContainer::TraitImpl {
        self_ty,
        impl_generics: Some(generics),
        ..
    } = container
    else {
        return false;
    };
    let name = self_ty.trim_start_matches('&').trim();
    leading_word(name) == name && contains_as_whole_word(generics, name)
}

/// The word `text` starts with.
fn leading_word(text: &str) -> &str {
    let text = text.trim_start();
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// The fields masked text reads through `self`, or `None` when it uses `self`
/// in another way: whole, or to call a method.
fn self_fields(masked: &str) -> Option<HashSet<&str>> {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut fields = HashSet::new();
    for (at, _) in masked.match_indices("self") {
        let after = &masked[at + "self".len()..];
        if masked[..at].ends_with(is_word) || after.starts_with(is_word) {
            continue;
        }
        let member = after.trim_start().strip_prefix('.')?.trim_start();
        let field = leading_word(member);
        let rest = member[field.len()..].trim_start();
        if field.is_empty() || rest.starts_with('(') || rest.starts_with("::") {
            return None;
        }
        fields.insert(field);
    }
    Some(fields)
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

/// Where `text` reads `name` whole, through a method, or through a field that
/// the changed statement names. A test of `out.count` says nothing about a
/// line that sets `out.price`.
fn outcome_reads<'t>(
    text: &'t str,
    name: &'t str,
    changed: &'t str,
) -> impl Iterator<Item = usize> + 't {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices(name).filter_map(move |(at, _)| {
        let after = &text[at + name.len()..];
        (!text[..at].ends_with(|ch: char| is_word(ch) || ch == '.')
            && !text[..at].ends_with("::")
            && !after.starts_with(is_word)
            && reads_whole(after, changed))
        .then_some(at)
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
    /// Known macros the workspace defines itself, so their names say nothing.
    redefined: Vec<&'static str>,
}

impl Body {
    fn parse(text: &str, redefined: &[&'static str]) -> Option<Self> {
        let parsed = SourceFile::parse(text, Edition::CURRENT);
        let function = parsed.tree().syntax().children().find_map(ast::Fn::cast)?;
        Some(Self {
            text: mask_comments_and_strings(text),
            block: function.body()?.syntax().clone(),
            redefined: redefined.to_vec(),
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
    /// All of the line has to: `if late { count += 1; }` and
    /// `.map(|item| item * 2)` start with code that runs and end with code
    /// that may not.
    fn always_run_statement(&self, line: usize) -> Option<String> {
        let at = self.line_start(line)?;
        let line = self.line_range(at);
        let whole = self
            .block
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .map(|token| usize::from(token.text_range().start()))
            .filter(|start| line.contains(start))
            .all(|start| self.always_runs(start, Pass::Production));
        let statement = self
            .always_runs(at, Pass::Production)
            .then(|| self.statement(at))??;
        whole.then(|| mask_comments_and_strings(&statement.text().to_string()))
    }

    /// The bytes from `at` to the end of its line.
    fn line_range(&self, at: usize) -> std::ops::Range<usize> {
        at..at + self.text[at..].find('\n').unwrap_or(self.text.len() - at)
    }

    /// The operands compared by each exact assertion macro that starts on a
    /// body line and always runs. A failure message is no operand.
    fn compared_operands(&self, line: usize, pass: Pass) -> Vec<std::ops::Range<usize>> {
        let Some(line) = self.line_start(line).map(|at| self.line_range(at)) else {
            return Vec::new();
        };
        self.block
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter_map(|call| {
                let start = usize::from(call.syntax().text_range().start());
                let name = macro_name(&call)?;
                let operands = match name.trim_start_matches("prop_") {
                    "assert" => 1,
                    "assert_eq" | "assert_ne" | "assert_matches" => 2,
                    _ => return None,
                };
                if self.redefined.contains(&name.as_str()) {
                    return None;
                }
                let tree = call.token_tree()?;
                (line.contains(&start) && self.always_runs(start, pass))
                    .then(|| leading_operands(&tree, operands))
            })
            .flatten()
            .collect()
    }

    /// Whether `name` at `read` is still the binding that the statement of the
    /// call at `at` left it: the read stands in the call's block or below it,
    /// and no inner pattern binds the name again.
    fn names_carrier_of(&self, at: usize, read: usize, name: &str) -> bool {
        let list = self.statement(at).and_then(|statement| statement.parent());
        let Some(token) = u32::try_from(read)
            .ok()
            .and_then(|read| self.block.token_at_offset(read.into()).right_biased())
        else {
            return false;
        };
        for node in token.parent_ancestors() {
            if Some(&node) == list.as_ref() {
                return true;
            }
            let bound = match ast::ForExpr::cast(node.clone()) {
                Some(repeat) => repeat.pat().map(|pattern| pattern_names(&pattern)),
                None => ast::StmtList::can_cast(node.kind()).then(|| {
                    node.children()
                        .flat_map(|item| bound_names(&item))
                        .collect()
                }),
            };
            if node == self.block
                || bound.is_some_and(|names: Vec<String>| names.iter().any(|own| own == name))
            {
                return false;
            }
        }
        false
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

    /// Whether an exit outside every closure and nested item may end the body,
    /// or the loop around `offset`, before it: a `return`, a `?`, a `break`, a
    /// `continue`, or a macro that may hold one.
    fn may_leave_before(&self, offset: TextSize, pass: Pass) -> bool {
        let mut stack = vec![self.block.clone()];
        while let Some(node) = stack.pop() {
            for child in node.children() {
                let range = child.text_range();
                if range.start() >= offset
                    || ast::ClosureExpr::can_cast(child.kind())
                    || ast::Item::can_cast(child.kind()) && !ast::MacroCall::can_cast(child.kind())
                {
                    continue;
                }
                let before = range.end() <= offset;
                let leaves = match child.kind() {
                    SyntaxKind::YIELD_EXPR => true,
                    SyntaxKind::RETURN_EXPR => {
                        pass != Pass::Property || !self.is_conditional(&child)
                    }
                    SyntaxKind::BREAK_EXPR | SyntaxKind::CONTINUE_EXPR => {
                        before && leaves_loop_around(&child, offset)
                    }
                    SyntaxKind::TRY_EXPR => before && !pass.is_test(),
                    // `std::process::exit(0)` ends a test that then passes.
                    SyntaxKind::CALL_EXPR => {
                        before
                            && ast::CallExpr::cast(child.clone())
                                .and_then(|call| call.expr())
                                .is_some_and(|called| {
                                    called.syntax().text().to_string().ends_with("exit")
                                })
                    }
                    SyntaxKind::MACRO_CALL => {
                        before
                            && !ast::MacroCall::cast(child.clone())
                                .is_some_and(|call| self.macro_stays(&call, pass))
                    }
                    _ => false,
                };
                if leaves {
                    return true;
                }
                stack.push(child);
            }
        }
        false
    }

    /// Whether a macro call cannot leave the function that holds it.
    fn macro_stays(&self, call: &ast::MacroCall, pass: Pass) -> bool {
        macro_name(call).is_some_and(|name| {
            let name = name.as_str();
            !self.redefined.contains(&name)
                && (STAYING_MACROS.contains(&name)
                    || EAGER_MACROS.iter().any(|(eager, _)| *eager == name))
        }) && !call
            .syntax()
            .descendants_with_tokens()
            .any(|element| match element.kind() {
                SyntaxKind::RETURN_KW => true,
                SyntaxKind::QUESTION => !pass.is_test(),
                _ => false,
            })
    }

    /// Whether the token at `at` is an operand of a std macro that the macro
    /// always evaluates.
    fn operand_always_runs(&self, call: &ast::MacroCall, at: &TextRange) -> bool {
        let Some(tree) = call.token_tree() else {
            return false;
        };
        let Some(count) = macro_name(call)
            .filter(|name| !self.redefined.contains(&name.as_str()))
            .and_then(|name| {
                EAGER_MACROS
                    .iter()
                    .find(|(eager, _)| *eager == name)
                    .map(|(_, count)| *count)
            })
        else {
            return false;
        };
        let earlier = || {
            tree.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .take_while(|token| token.text_range().start() < at.start())
        };
        let commas = earlier()
            .filter(|token| {
                token.kind() == SyntaxKind::COMMA && token.parent().as_ref() == Some(tree.syntax())
            })
            .count();
        // Another macro's operands inside this one, as in `vec![skip!(run())]`.
        let nested = tree
            .syntax()
            .descendants()
            .skip(1)
            .filter(|inner| inner.text_range().contains(at.start()))
            .any(|inner| {
                inner
                    .prev_sibling_or_token()
                    .is_some_and(|before| before.kind() == SyntaxKind::BANG)
            });
        commas < count
            && !nested
            && !earlier().any(|token| {
                // A token tree spells `&&` as two `&`.
                let doubled = token.kind() == SyntaxKind::AMP
                    && token
                        .next_token()
                        .is_some_and(|next| next.kind() == SyntaxKind::AMP);
                doubled
                    || matches!(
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
                        // `#[cfg(unix)]` before an argument.
                        | SyntaxKind::POUND
                    )
            })
    }

    /// Whether a branch or arm of this body encloses the node.
    fn is_conditional(&self, node: &SyntaxNode) -> bool {
        node.ancestors()
            .take_while(|outer| *outer != self.block)
            .any(|outer| matches!(outer.kind(), SyntaxKind::IF_EXPR | SyntaxKind::MATCH_ARM))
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
        let operands = at..self.text.len() - after_call(&self.text[at..]).len();
        for borrowed in statement
            .descendants()
            .filter(|node| operands.contains(&usize::from(node.text_range().start())))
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
            if carriers
                .iter()
                .any(|name| outcome_reads(&text, name, changed).next().is_some())
            {
                carriers.extend(whole_binding(&next));
            } else {
                // A new binding of the name no longer holds the outcome.
                for name in bound_names(&next) {
                    carriers.remove(&name);
                }
            }
            carriers.retain(|name| !resets(&next, &text, name));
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

/// Methods that discard a value or a part of it.
const DISCARDING_METHODS: [&str; 11] = [
    "clear",
    "clone_from",
    "drain",
    "fill",
    "iter_mut",
    "pop",
    "retain",
    "set",
    "splice",
    "take",
    "truncate",
];

/// Whether a statement may give `name` a value of its own: `name = 7`,
/// `(name, _) = pair`, `name.log.clear()`, or any later `&mut name`, which
/// covers `mem::take(&mut name)` and an alias that is written through.
fn resets(statement: &SyntaxNode, text: &str, name: &str) -> bool {
    let assigned = statement
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|binary| {
            matches!(
                binary.op_kind(),
                Some(ast::BinaryOp::Assignment { op: None })
            )
        })
        .filter_map(|binary| binary.lhs())
        .any(|target| contains_as_whole_word(&target.syntax().text().to_string(), name));
    assigned
        || DISCARDING_METHODS.iter().any(|method| {
            call_sites(text, method).any(|at| receiver_root(text, at).as_deref() == Some(name))
        })
        || text
            .split("&mut ")
            .skip(1)
            .any(|borrowed| leading_word(borrowed) == name)
}

/// Whether a `break` or `continue` before `offset` skips the code there: its
/// loop holds both. A labeled one may leave any block.
fn leaves_loop_around(exit: &SyntaxNode, offset: TextSize) -> bool {
    exit.children()
        .any(|part| ast::Lifetime::can_cast(part.kind()))
        || exit
            .ancestors()
            .find(|outer| {
                matches!(
                    outer.kind(),
                    SyntaxKind::FOR_EXPR | SyntaxKind::WHILE_EXPR | SyntaxKind::LOOP_EXPR
                )
            })
            .is_none_or(|outer| outer.text_range().contains(offset))
}

/// The last path segment of a macro call.
fn macro_name(call: &ast::MacroCall) -> Option<String> {
    Some(call.path()?.segment()?.name_ref()?.text().to_string())
}

/// The ranges of the first `count` operands of a macro call.
fn leading_operands(tree: &ast::TokenTree, count: usize) -> Vec<std::ops::Range<usize>> {
    let range = tree.syntax().text_range();
    let (open, close) = (usize::from(range.start()) + 1, usize::from(range.end()) - 1);
    let mut start = open;
    tree.syntax()
        .children_with_tokens()
        .filter(|element| element.kind() == SyntaxKind::COMMA)
        .map(|comma| usize::from(comma.text_range().start()))
        .chain([close])
        .take(count)
        .map(|end| {
            let operand = start..end;
            start = end + 1;
            operand
        })
        .collect()
}

fn pattern_names(pattern: &ast::Pat) -> Vec<String> {
    pattern
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|name| name.name())
        .map(|name| name.text().to_string())
        .collect()
}

fn bound_names(statement: &SyntaxNode) -> Vec<String> {
    ast::LetStmt::cast(statement.clone())
        .and_then(|binding| binding.pat())
        .map(|pattern| pattern_names(&pattern))
        .unwrap_or_default()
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
    // Any node: the attribute of `#[cfg(unix)] assert!(..);` is a child of the
    // expression around the macro call.
    if node.children().any(|part| ast::Attr::can_cast(part.kind())) {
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
            .is_some_and(|call| child.is_none() || body.operand_always_runs(&call, at)),
        _ => true,
    }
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
