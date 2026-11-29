//! Bounded helper-call transfer (#3296, P4 of #3215).
//!
//! When the changed behavior sits inside a helper that related tests
//! reach only through a short, statically resolvable call chain
//! (`test -> classify -> is_word_start`), the exact input literals the
//! tests provide never cross the helper edge: the helper-owned probe
//! reports no static path and the transitive-reach limitation can only
//! hint that a caller "may lead here".
//!
//! This module is the one helper-transfer authority. It resolves the
//! bounded chain once and is consumed by the relation (test
//! relatedness) and activation (exact input rows) stages, so every
//! surface sees the same decision.
//!
//! V1 transfers only:
//!
//! - direct same-crate calls with a **unique callee identity** (the
//!   #2971 workspace-complete uniqueness rule);
//! - **positional argument-to-parameter binding** where each bound
//!   argument is a literal or the caller's own parameter (resolved
//!   through the caller's rows);
//! - chains of at most [`MAX_HELPER_HOPS`] hops, acyclic, with a
//!   single caller and a single call site per hop;
//! - reach only through a caller that calls the helper at several direct
//!   sites (#14918, [`HelperHop::multi_site`]): no rows bind and no result
//!   forwards across such a hop.
//!
//! Everything else stops at a named edge: recursion, an ambiguous or
//! unknown callee, a computed (non-literal, non-parameter) argument,
//! multi-caller binding, and hop exhaustion. Call reach
//! alone never establishes propagation or discrimination — the oracle
//! still has to observe the sink through the ordinary evidence stages.

mod cross_crate_hop;
mod cross_crate_path;
pub(super) use cross_crate_path::public_path;
mod audited_macro_roots;
mod macro_argument;
mod own_crate_test_hop;
mod qualified_hop;
mod returned_ledger;
pub(crate) use returned_ledger::{ReturnedLedger, returned_ledger};
#[cfg(test)]
mod asserting_entry_tests;
mod field_projection;
#[cfg(test)]
mod method_hop_tests;
#[cfg(test)]
mod multi_caller_tests;
#[cfg(test)]
mod multi_site_tests;
#[cfg(test)]
mod receiver_shape_tests;
mod receiver_value;
mod result_identity;
pub(in crate::analysis) use receiver_value::single_tuple_field_type;
pub(in crate::analysis::classify) use receiver_value::{
    is_receiver_cell, project_receiver_field, receiver_cell_value,
};
pub(in crate::analysis) use result_identity::{
    asserting_entry_result_identity, free_mapped_entry_result_identity,
    method_entry_result_identity,
};
mod selected_inherent_call;
pub(in crate::analysis) use field_projection::{
    ARITHMETIC_FIELD_LIMIT_PREFIX, FieldProjectionReceipt, field_projection_receipt,
    transformed_field_arithmetic_limitation,
};
pub(in crate::analysis) use selected_inherent_call::{
    SelectedInherentCall, selected_inherent_calls,
};

use super::value_transfer::ExactInputs;
use crate::analysis::facts::{CallFact, FunctionImplContext, FunctionSummary, RustIndex};
use std::collections::BTreeSet;

/// The configured hop bound for helper transfer. Exceeding it yields a
/// typed limitation naming the chain's stop, never a silent drop.
pub(crate) const MAX_HELPER_HOPS: usize = 3;

/// Bounded evaluation context for helper returns whose bodies call
/// other helpers (#3296 recursive row). `depth` counts helper-return
/// evaluations on the current path — the same explicit
/// [`MAX_HELPER_HOPS`] bound the caller-side chain enforces — and
/// `states` records each `(helper, bound inputs)` state already
/// evaluated: a repeated state is a true cycle (the same inputs take
/// the same arm), while distinct inputs unroll within the bound.
pub(crate) struct HelperEval<'a> {
    index: &'a RustIndex,
    workspace_complete: bool,
    depth: usize,
    states: Vec<String>,
}

impl<'a> HelperEval<'a> {
    pub(crate) fn root(index: &'a RustIndex, workspace_complete: bool) -> Self {
        HelperEval {
            index,
            workspace_complete,
            depth: 0,
            states: Vec::new(),
        }
    }

    /// The source text of the file that holds `helper`, when the index has it.
    pub(super) fn source_of(&self, helper: &FunctionSummary) -> Option<String> {
        self.index
            .files()
            .get(&helper.file)
            .map(|facts| facts.source.to_string())
    }

    /// Enter the evaluation of `helper` over `inputs`: refuse a state
    /// already on the path (a cycle) or a path at the hop bound, and
    /// return the advanced context for the body's evaluation.
    fn enter(&self, helper: &FunctionSummary, inputs: &ExactInputs) -> Option<HelperEval<'a>> {
        if self.depth >= MAX_HELPER_HOPS {
            return None;
        }
        let key = format!(
            "{}|{}",
            helper.name,
            inputs
                .iter()
                .map(|(parameter, value)| format!("{parameter}={value}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        if self.states.iter().any(|state| state == &key) {
            return None;
        }
        let mut states = self.states.clone();
        states.push(key);
        Some(HelperEval {
            index: self.index,
            workspace_complete: self.workspace_complete,
            depth: self.depth + 1,
            states,
        })
    }
}

/// Resolve one nested direct call inside a helper body (`label_of("a")`
/// as a match arm value) over the calling helper's bound inputs. The
/// decomposition, uniqueness, and splittability checks are the shared
/// direct-call authority; argument binding stays strict (a literal or
/// a parameter bound in `inputs`). A cycle or the hop bound refuses
/// (fail closed).
pub(crate) fn nested_call_value(
    call: &str,
    inputs: &ExactInputs,
    eval: &HelperEval<'_>,
) -> Option<super::value_transfer::TypedValue> {
    if !eval.workspace_complete {
        return None;
    }
    let super::activation::ResolvedOperand::Call { callee, arguments } =
        super::activation::resolve_direct_call(call, eval.index, eval.workspace_complete)?
    else {
        return None;
    };
    let mut bound = ExactInputs::new();
    let parameters = super::activation::function_parameters(&callee);
    for (index, argument) in arguments.iter().enumerate() {
        let parameter = parameters
            .get(index)
            .cloned()
            .unwrap_or_else(|| format!("arg{index}"));
        let value = strict_literal(argument).or_else(|| inputs.get(argument.trim()).cloned())?;
        bound.insert(parameter, value);
    }
    helper_return_value(&callee, &bound, eval)
}

/// How a method hop's caller-side receiver is bound (#13411). Every consumer
/// that reads the receiver as "a parameter of the caller" must go through
/// [`HopReceiver::parameter`], so a receiver of any other binding can never be
/// misread as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiverBinding {
    /// A typed parameter of the caller (`fn run(re: &Regex)`): the only binding
    /// ripr forms today.
    Parameter,
}

/// The caller-side receiver of a method hop and how it is bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HopReceiver {
    pub(crate) name: String,
    pub(crate) binding: ReceiverBinding,
}

impl HopReceiver {
    /// The receiver name when it is a parameter of the caller, else `None`.
    pub(crate) fn parameter(&self) -> Option<&str> {
        match self.binding {
            ReceiverBinding::Parameter => Some(self.name.as_str()),
        }
    }
}

impl HelperHop {
    /// Whether this hop carries reach only (#6614 macro argument, #14918
    /// multi-site call): it binds no argument rows and forwards no result.
    /// Every argument-binding and result-forwarding consumer refuses such a
    /// hop; reach consumers accept it.
    pub(crate) fn reach_only(&self) -> bool {
        self.through_macro || self.multi_site
    }
}

/// One hop of a resolved helper chain: the caller, the call site, and
/// the positional argument texts at that site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HelperHop {
    pub(crate) caller: FunctionSummary,
    pub(crate) call_text: String,
    pub(crate) arguments: Vec<String>,
    /// The caller-side receiver of a method hop (#9329): the plain
    /// identifier `b` of `b.to_string_as(si)`. `arguments` stay positional
    /// and exclude it. `None` for a direct free call and a macro hop. A
    /// consumer that binds `arguments` positionally treats a hop with a
    /// receiver as unbindable unless it handles the receiver itself.
    pub(crate) receiver: Option<HopReceiver>,
    /// The caller hands the callee to a local `macro_rules!` macro as an
    /// identifier token (`twice!(base_rate)`, #6614) instead of calling it.
    /// ripr does not expand macros: such a hop carries reach only. It never
    /// forwards the callee's result, binds no argument rows, and has no
    /// `arguments`.
    pub(crate) through_macro: bool,
    /// The caller calls the callee at more than one direct site (#14918):
    /// `parse` builds `number(parts[0])?`, `number(parts[1])?` and
    /// `number(parts[2])?`. A test that reaches the caller reaches the callee
    /// as surely as through a single site, but no one site's arguments stand
    /// for the others, so the hop carries reach only: it binds no argument
    /// rows (`arguments` is empty) and never forwards the callee's result.
    pub(crate) multi_site: bool,
    /// Bound by the own-module qualified-call route (#8999). Its receiver
    /// entry needs the stricter identity rules, and the hop establishes only
    /// reach, never result forwarding. Preserve this provenance through chains.
    pub(crate) module_qualified: bool,
    /// Bound by the cross-crate route (#11401): the path the call is spelled
    /// through, led by the one crate name read from the caller package's
    /// `[dependencies]` and followed by any public modules down to the callee
    /// (`wscore::discount(..)` holds `wscore`, `wscore::pricing::discount(..)`
    /// holds `wscore::pricing`). Such a hop is also
    /// `module_qualified`, so every consumer that has no cross-crate proof
    /// keeps refusing it; only the tail-forwarding rule reads this name.
    pub(crate) crate_qualifier: Option<String>,
    /// Some indexed file binds a [`TRANSPARENT_STD_MACROS`] name to
    /// something other than the standard macro (a `macro_rules!`, an
    /// import, a glob or `#[macro_use]`), so no bare macro in the caller
    /// is trusted to be transparent (#10351).
    pub(crate) transparent_macros_rebound: bool,
    /// The audited macro crate roots (`tracing`, `log`, `anyhow`,
    /// `serde_json`) the caller spells as a macro path root and whose file
    /// names the registry crate by them (#10357), so `tracing::info!(..)` or
    /// `serde_json::json!(..)` there is transparent when its arguments do not
    /// mention the callee. Empty when the caller spells none or the proof
    /// fails.
    pub(crate) verified_macro_roots: Vec<&'static str>,
    /// The `.unwrap_or_else(<path>)` handler paths in the caller's body whose
    /// target is one workspace function that only diverges (#9638), so an
    /// `Ok` value passes through that unwrap unchanged. Resolved once at hop
    /// construction, where the index is in hand; empty when none qualifies.
    pub(crate) diverging_handlers: Vec<String>,
}

/// The resolved chain for one helper. `stop_above` names the first
/// unsupported edge above the resolved hops (an upper bound reached, a
/// recursion, or an ambiguous grand-caller); it does not invalidate the
/// hops below it, which may still carry direct test rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HelperChain {
    pub(crate) hops: Vec<HelperHop>,
    pub(crate) stop_above: Option<String>,
}

impl HelperChain {
    /// The function a related test can call directly: the topmost
    /// resolved hop's caller.
    #[cfg(test)]
    pub(crate) fn entry_name(&self) -> Option<&str> {
        self.hops.last().map(|hop| hop.caller.name.as_str())
    }
}

const UNIQUENESS_STOP_PREFIX: &str = "callee `";
const UNIQUENESS_STOP_SUFFIX: &str = "` is not a unique function in the workspace";

fn uniqueness_stop_edge(callee_name: &str) -> String {
    format!("{UNIQUENESS_STOP_PREFIX}{callee_name}{UNIQUENESS_STOP_SUFFIX}")
}

/// The callee named by a uniqueness refusal on `chain`, if that is the
/// stop. Relation and row transfer stay refused; this only names the
/// ambiguous function so classification can abstain instead of claiming
/// that no test reaches the owner (#7080).
pub(crate) fn uniqueness_refusal_callee(chain: &HelperChain) -> Option<&str> {
    let name = chain
        .stop_above
        .as_deref()?
        .strip_prefix(UNIQUENESS_STOP_PREFIX)?
        .strip_suffix(UNIQUENESS_STOP_SUFFIX)?;
    (!name.is_empty() && !name.contains('`')).then_some(name)
}

/// The ambiguous helper-chain entry a test actually calls, when the chain
/// stopped only because a callee name is not unique.
///
/// A unique caller of that name (`outer` wrapping a non-unique `inner`) is
/// not an entry: tests that call the unique wrapper still read
/// `no_static_path` (the `helper_chain_controls` and
/// `rust_transitive_reach_positive` pins). A non-unique caller
/// (`from_str` wrapping a non-unique `parse`) is another ambiguous entry
/// the tests may invoke; naming it is the same uniqueness refusal.
/// When the stop name is also a resolved hop (`A::parse` calling unique
/// `op`), bind that hop the same way extras bind wrappers: a qualified
/// sibling (`B::parse`) is not the hop. Bare unresolved `parse(` still
/// enters (#7268 / #7080).
pub(crate) fn ambiguous_helper_entry_called_by_tests<'a>(
    chain: &'a HelperChain,
    index: &'a RustIndex,
) -> Option<&'a str> {
    let stop_name = uniqueness_refusal_callee(chain)?;
    if tests_enter_uniqueness_stop(chain, index, stop_name) {
        return Some(stop_name);
    }
    let mut extras: Vec<&str> = direct_callers(stop_name, index)
        .into_iter()
        .filter(|caller| {
            !callee_is_unique(&caller.name, index)
                && tests_call_function(index, caller)
                && caller_invokes_named_entry(caller, stop_name, index)
        })
        .map(|caller| caller.name.as_str())
        .collect();
    extras.sort_unstable();
    extras.first().copied()
}

/// The hop whose caller is the uniqueness-stop name, when resolution
/// recorded that hop before stopping on the shared name.
fn uniqueness_stop_hop<'a>(chain: &'a HelperChain, stop_name: &str) -> Option<&'a FunctionSummary> {
    chain
        .hops
        .iter()
        .find(|hop| hop.caller.name == stop_name)
        .map(|hop| &hop.caller)
}

fn tests_enter_uniqueness_stop(chain: &HelperChain, index: &RustIndex, stop_name: &str) -> bool {
    match uniqueness_stop_hop(chain, stop_name) {
        Some(function) => {
            tests_call_function(index, function) || tests_call_unresolved_name(index, stop_name)
        }
        None => tests_call_name(index, stop_name),
    }
}

fn tests_call_name(index: &RustIndex, name: &str) -> bool {
    tests_call_matching(index, name, |kind| {
        kind_is_workspace_entry(index, name, kind)
    })
}

/// Bare `parse(` / `r#parse(` / spaced and turbofish free calls. A
/// type-qualified sibling is not unresolved (#7268).
fn tests_call_unresolved_name(index: &RustIndex, name: &str) -> bool {
    tests_call_matching(index, name, |kind| matches!(kind, NamedEntryKind::Free))
}

/// The extras wrapper is one `FunctionSummary`. A same-named sibling
/// that tests call (`VersionReq::from_str`) must not credit a free
/// `from_str` that actually wraps the uniqueness stop.
fn tests_call_function(index: &RustIndex, function: &FunctionSummary) -> bool {
    tests_call_matching(index, &function.name, |kind| {
        kind_targets_function(function, kind)
    })
}

fn tests_call_matching(
    index: &RustIndex,
    name: &str,
    kind_matches: impl Fn(&NamedEntryKind) -> bool,
) -> bool {
    // #9086: the import answer is needed only for a free-call spelling of the
    // name, so it is computed lazily, and at most once per indexed file here
    // (a file with N tests was parsed N times per query). The run memo in
    // `source_imports_foreign_entry` additionally shares it across queries.
    let file_imports: std::cell::RefCell<std::collections::BTreeMap<&std::path::Path, bool>> =
        std::cell::RefCell::new(std::collections::BTreeMap::new());
    !name.is_empty()
        && index.tests().iter().any(|test| {
            let file_facts = index.files().get(&test.file);
            let per_test: std::cell::Cell<Option<bool>> = std::cell::Cell::new(None);
            let imports_of = || match &file_facts {
                Some(facts) => {
                    if let Some(known) = file_imports.borrow().get(test.file.as_path()) {
                        return *known;
                    }
                    let known = source_imports_foreign_entry(index, facts.source.as_ref(), name);
                    file_imports.borrow_mut().insert(test.file.as_path(), known);
                    known
                }
                None => match per_test.get() {
                    Some(known) => known,
                    None => {
                        let known = source_imports_foreign_entry(index, test.body.as_str(), name);
                        per_test.set(Some(known));
                        known
                    }
                },
            };
            test.calls.iter().any(|call| {
                call.name == name
                    && named_entry_kinds(&call.text, name).iter().any(|kind| {
                        let free_shadowed = matches!(kind, NamedEntryKind::Free)
                            && (imports_of()
                                || local_binding_shadows(
                                    index,
                                    LocalBindingSubject {
                                        file: &test.file,
                                        body: test.body.as_str(),
                                        start_line: test.start_line,
                                        nested_fn_names: &test.nested_fn_names,
                                        let_bindings: &test.let_bindings,
                                    },
                                    name,
                                    call.line,
                                ));
                        !free_shadowed && kind_matches(kind)
                    })
            })
        })
}

/// Import identity only. Do not reuse `test_call_is_shadowed`: uniqueness
/// would hide every #7080 entry.
fn source_imports_foreign_entry(index: &RustIndex, source: &str, name: &str) -> bool {
    source_imports_foreign_entry_among(source, name, &index.package_names)
}

/// [`source_imports_foreign_entry`] against an explicit crate-name set, so a
/// caller that widens the set (own-package library names, #11401) keeps the
/// memo keyed by exactly the names it asked about.
fn source_imports_foreign_entry_among(
    source: &str,
    name: &str,
    package_names: &BTreeSet<String>,
) -> bool {
    // Pure in the source, the name and the package names, and asked once per
    // (probe, helper chain, test), each time re-parsing the whole test file;
    // two files that were fast alone took 37 s together (#9086). Each
    // classification worker scope (rayon `map_init` in the Rust language
    // analysis, not one scope per run) computes each answer once.
    let query = format!(
        "{name}\0{}",
        package_names
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\0")
    );
    crate::analysis::syntax::run_memo::memoize_with(
        crate::analysis::syntax::run_memo::Product::ForeignEntryImport,
        0,
        &query,
        source,
        || {
            let renamed_import = super::reveal::flattened_use_paths(source)
                .iter()
                .any(|import| {
                    import.alias.as_deref() == Some(name)
                        && import.path.rsplit("::").next() != Some(name)
                });
            renamed_import
                || super::reveal::file_imports_foreign_callee_name(source, name, package_names)
        },
    )
}

struct LocalBindingSubject<'a> {
    file: &'a std::path::Path,
    body: &'a str,
    start_line: usize,
    nested_fn_names: &'a [String],
    let_bindings: &'a [crate::analysis::facts::LetBindingFact],
}

/// Local `fn` / `let` bindings only. Do not reuse `test_call_is_shadowed`:
/// that function also treats a non-unique workspace name as shadowed, which
/// would make every #7080 entry look unentered. Lexical-fallback files use
/// the masked-body scanners because their parser facts are empty.
fn local_binding_shadows(
    index: &RustIndex,
    subject: LocalBindingSubject<'_>,
    name: &str,
    call_line: usize,
) -> bool {
    let body_line = call_line.saturating_sub(subject.start_line);
    let lexical = index
        .files()
        .get(subject.file)
        .is_some_and(|facts| facts.used_lexical_fallback);
    if lexical {
        let masked = crate::analysis::extract::mask_comments_and_strings(subject.body);
        crate::analysis::extract::ShadowAuthority::LexicalMaskedBody
            .body_shadows_callee_at_line(&masked, name, body_line)
    } else {
        crate::analysis::extract::ShadowAuthority::ParserBodyFacts {
            nested_fn_names: subject.nested_fn_names,
            let_bindings: subject.let_bindings,
        }
        .body_shadows_callee_at_line("", name, body_line)
    }
}

/// The wrapper invokes `stop_name` as a free or path-qualified function,
/// not as a receiver call (`req.parse()` is not wrapping helper `parse`).
/// A wrapper-local `fn`/`let` of that name is not the refused helper.
fn caller_invokes_named_entry(
    caller: &FunctionSummary,
    stop_name: &str,
    index: &RustIndex,
) -> bool {
    let file_facts = index.files().get(&caller.file);
    let source = match &file_facts {
        Some(facts) => facts.source.as_ref(),
        None => caller.body.as_str(),
    };
    let imports = source_imports_foreign_entry(index, source, stop_name);
    caller.calls.iter().any(|call| {
        call.name == stop_name
            && named_entry_kinds(&call.text, stop_name).iter().any(|kind| {
                let free_shadowed = matches!(kind, NamedEntryKind::Free)
                    && (imports
                        || local_binding_shadows(
                            index,
                            LocalBindingSubject {
                                file: &caller.file,
                                body: caller.body.as_str(),
                                start_line: caller.start_line,
                                nested_fn_names: &caller.nested_fn_names,
                                let_bindings: &caller.let_bindings,
                            },
                            stop_name,
                            call.line,
                        ));
                !free_shadowed && kind_is_workspace_entry(index, stop_name, kind)
            })
    })
}

/// Whether a recorded test call invokes `callee_name` as a free function
/// (`parse(...)`, `parse (...)`, `parse::<T>(...)`) or a path-qualified
/// associated function (`Version::parse(...)`). A receiver call
/// (`req.parse()`, `req.r#parse()`) shares the bare name but is not that
/// entry (#7080 / #7270 / identity, not token coincidence). Comments and
/// strings are masked
/// first because `CallFact.text` is the original source line: a receiver
/// on the same line as `"parse("` must not look like an entry.
#[cfg(test)]
fn test_call_invokes_named_entry(text: &str, callee_name: &str) -> bool {
    named_entry_self_type(text, callee_name).is_some()
}

/// A path-qualified call (`serde_json::from_str`) is an entry only when
/// some workspace function of that name could be the `T` in `T::name(`
/// (`FunctionImplContext::may_be_target_of_type_path`). Free-function
/// calls have no `T` and still enter. Every matching occurrence on the
/// line is considered: a leading foreign qualify must not hide a later
/// workspace entry on the same `CallFact.text`.
fn kind_is_workspace_entry(index: &RustIndex, name: &str, kind: &NamedEntryKind) -> bool {
    match kind {
        NamedEntryKind::Free => true,
        NamedEntryKind::TypePath(self_type) => index
            .functions()
            .iter()
            .filter(|function| function.name == name)
            .any(|function| function.impl_context.may_be_target_of_type_path(self_type)),
        NamedEntryKind::UnparsedQualifier => false,
    }
}

fn kind_targets_function(function: &FunctionSummary, kind: &NamedEntryKind) -> bool {
    match kind {
        NamedEntryKind::Free => matches!(
            function.impl_context,
            FunctionImplContext::Free | FunctionImplContext::Unknown
        ),
        NamedEntryKind::TypePath(self_type) => {
            function.impl_context.may_be_target_of_type_path(self_type)
        }
        NamedEntryKind::UnparsedQualifier => false,
    }
}

/// `Some(None)` is a free-function call of `callee_name`. `Some(Some(T))`
/// is `T::callee_name(`. `None` means the text does not invoke that entry.
#[cfg(test)]
fn named_entry_self_type(text: &str, callee_name: &str) -> Option<Option<String>> {
    named_entry_kinds(text, callee_name)
        .into_iter()
        .find_map(|kind| match kind {
            NamedEntryKind::Free => Some(None),
            NamedEntryKind::TypePath(self_type) => Some(Some(self_type)),
            NamedEntryKind::UnparsedQualifier => None,
        })
}

#[derive(Debug, PartialEq, Eq)]
enum NamedEntryKind {
    Free,
    TypePath(String),
    UnparsedQualifier,
}

fn named_entry_kinds(text: &str, callee_name: &str) -> Vec<NamedEntryKind> {
    if callee_name.is_empty() {
        return Vec::new();
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut kinds = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'('
            && let Some((start, end)) =
                crate::analysis::extract::call_name_bounds_before_paren(&masked, i)
            && masked[start..end] == *callee_name
        {
            // `r#parse` is the same ident as `parse`. Skip one preceding
            // `r#` so `.` / `::` / `fn` see the qualifier, not `#` (#7270).
            let before_name = skip_raw_ident_prefix_before(&masked, start);
            let raw_before = masked[..before_name].chars().next_back();
            let prefix = masked[..before_name].trim_end();
            let enters = match raw_before {
                Some(character) if character.is_ascii_alphanumeric() || character == '_' => false,
                _ => {
                    !matches!(prefix.chars().next_back(), Some('.'))
                        && !prefix_introduces_fn_item(prefix)
                }
            };
            if enters {
                kinds.push(named_entry_kind_from_prefix(prefix));
            }
        }
        i += 1;
    }
    kinds
}

/// Byte index immediately before one preceding `r#`, or `name_start` when
/// none is present. `call_name_bounds_before_paren` does not consume `r#`,
/// so `req.r#parse()` would otherwise see `raw_before = '#'` and miss the
/// receiver (same for `foreign::r#parse()` and `fn r#parse`) (#7270).
fn skip_raw_ident_prefix_before(text: &str, name_start: usize) -> usize {
    match text.get(..name_start) {
        Some(prefix) if prefix.ends_with("r#") => name_start.saturating_sub(2),
        _ => name_start,
    }
}

/// `fn parse()` / `pub fn parse()` is an item, not a call. `CallFact.text`
/// is the original source line, so a test named after the ambiguous
/// helper would otherwise look like a free-function entry (#7080 /
/// `property_macro_noop_named_test`).
fn prefix_introduces_fn_item(prefix: &str) -> bool {
    prefix.split_whitespace().next_back() == Some("fn")
}

fn named_entry_kind_from_prefix(prefix: &str) -> NamedEntryKind {
    let trimmed = prefix.trim_end();
    let Some(before_colon) = trimmed.strip_suffix("::") else {
        return NamedEntryKind::Free;
    };
    let before = before_colon.trim_end();
    if before.is_empty() {
        return NamedEntryKind::Free;
    }
    match type_path_self_type(before) {
        Some(self_type) => NamedEntryKind::TypePath(self_type),
        None => NamedEntryKind::UnparsedQualifier,
    }
}

fn type_path_self_type(before_colon: &str) -> Option<String> {
    let stripped = strip_trailing_generic_args(before_colon)?;
    let bytes = stripped.as_bytes();
    let mut start = bytes.len();
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let ident = &stripped[start..];
    (!ident.is_empty()).then(|| ident.to_string())
}

/// Drop a trailing `::<T>` / `<T>` so `Parser::<u8>` yields `Parser`.
/// Unbalanced brackets fail closed.
fn strip_trailing_generic_args(text: &str) -> Option<&str> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with('>') {
        return Some(trimmed);
    }
    let bytes = trimmed.as_bytes();
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate().rev() {
        match byte {
            b'>' => depth += 1,
            b'<' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
                if depth == 0 {
                    let before = trimmed[..index].trim_end();
                    let before = before.strip_suffix("::").unwrap_or(before).trim_end();
                    return strip_trailing_generic_args(before);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `callee_name` names exactly one function in the index (the
/// #2971 uniqueness rule; the caller must already have established
/// workspace completeness — a partial index would make a same-named
/// function in an unindexed file invisible and the name falsely
/// unique).
pub(crate) fn callee_is_unique(callee_name: &str, index: &RustIndex) -> bool {
    !callee_name.is_empty()
        && index
            .functions()
            .iter()
            .filter(|function| function.name == callee_name)
            .count()
            == 1
}

/// [`callee_is_unique`] memoized for a fixed [`RustIndex`] within a run memo
/// scope (#7088): `test_call_is_shadowed` asks this once per callee, not once
/// per wrapper call.
fn callee_is_unique_cached(callee_name: &str, index: &RustIndex) -> bool {
    // The index address plus its storage identity (arena addresses and the
    // function-membership revision): `push_function` on the same index, or
    // another index reusing the address, must not read a stale answer.
    let index_id = format!(
        "{:p}:{:?}",
        std::ptr::from_ref(index),
        index.storage_identity()
    );
    crate::analysis::syntax::run_memo::memoize_with(
        crate::analysis::syntax::run_memo::Product::ForeignEntryImport,
        1,
        callee_name,
        &index_id,
        || callee_is_unique(callee_name, index),
    )
}

/// The functions that call `callee_name` directly. Recursion
/// (`function.name == callee_name`) is excluded here and named by the
/// resolver — a self-recursive helper is a bound, not a transfer.
pub(crate) fn direct_callers<'a>(
    callee_name: &str,
    index: &'a RustIndex,
) -> Vec<&'a FunctionSummary> {
    index
        .functions()
        .iter()
        .filter(|function| {
            function.name != callee_name
                && function.calls.iter().any(|call| call.name == callee_name)
        })
        .collect()
}

/// The bare type name of an inherent/trait impl self type, if any.
pub(in crate::analysis) fn impl_self_type(function: &FunctionSummary) -> Option<String> {
    match &function.impl_context {
        crate::analysis::facts::FunctionImplContext::Impl { self_type } => self_type
            .split('<')
            .next()
            .unwrap_or(self_type)
            .rsplit("::")
            .next()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

/// Receiver identity of a method call site (#5352): `self` inside the
/// same impl, or a value constructed from the callee's own type
/// (`Parser { .. }.parse()`, `Parser::new(..).parse()`). A variable
/// receiver (`parser.parse()`) is not typed here and never binds.
#[derive(Debug, PartialEq, Eq)]
enum MethodReceiver {
    SelfReceiver,
    Constructed(String),
}

/// Whether `receiver` ends in the whole word `self` (#15301): the word
/// may follow any character that cannot continue a path or identifier
/// (`=self`, `{self`, `,self`, `!self`, `&self`, `(self`, a space; any
/// Unicode identifier-continue character joins the name), so
/// `self.unit()` binds in `let r=self.unit()?;`. `self.field.m()`
/// (receiver `self.field`), `x.self` and `myself` never match.
fn receiver_ends_with_self(receiver: &str) -> bool {
    let Some(before) = receiver.strip_suffix("self") else {
        return false;
    };
    before.chars().next_back().is_none_or(|c| {
        !(unicode_ident::is_xid_continue(c) || matches!(c, '_' | '.' | ':' | '$' | '#'))
    })
}

/// A receiver expression that is exactly a constructed value of an
/// upper-case type: its text ends with the constructor's closing bracket
/// (`Parser::new(1)`, `Parser { .. }`). A receiver ending in a variable
/// (`check(Parser::new(1), p.parse())`, where `p` is the actual
/// receiver) never binds to an earlier constructed argument.
fn constructed_receiver(receiver: &str) -> Option<MethodReceiver> {
    let (open_char, close_char) = match receiver.as_bytes().last() {
        Some(b'}') => ('{', '}'),
        Some(b')') => ('(', ')'),
        _ => return None,
    };
    // Scan backward from that closing bracket only. An opener with no
    // matching closer aborts the scan (fail closed) instead of
    // underflowing `depth`.
    let mut depth = 0usize;
    let mut start = None;
    for (at, ch) in receiver.char_indices().rev() {
        if ch == close_char {
            depth += 1;
        } else if ch == open_char {
            let next = depth.checked_sub(1)?;
            depth = next;
            if depth == 0 {
                start = Some(at);
                break;
            }
        }
    }
    let head = receiver[..start?].trim_end();
    let ty = head
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .next()
        .unwrap_or("")
        .split("::")
        .next()
        .unwrap_or("");
    (!ty.is_empty()
        && ty
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase() || c == '_'))
    .then(|| MethodReceiver::Constructed(ty.to_string()))
}

/// The receiver of a rustfmt-chained method call whose line starts with
/// `.callee(` (#15301): `Parser {\n    n,\n}\n.parse()`. The receiver text
/// is the caller body before the call line, and only a constructed value
/// binds (a variable or call-result receiver stays unbound). `None` when
/// the line is not exactly that shape or the body does not line up with
/// the call fact.
fn own_line_method_site(
    caller: &FunctionSummary,
    call: &crate::analysis::facts::CallFact,
    callee_name: &str,
) -> Option<(usize, MethodReceiver)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(&call.text);
    let dot = masked.find(&format!(".{callee_name}("))?;
    if !masked[..dot].trim().is_empty() {
        return None;
    }
    let paren = dot + callee_name.len() + 1;
    let index = call.line.checked_sub(caller.start_line)?;
    let lines: Vec<&str> = caller.body.lines().collect();
    if lines.get(index)?.trim() != call.text.trim() {
        return None;
    }
    let before = lines[..index].join("\n");
    let receiver = crate::analysis::extract::mask_comments_and_strings(&before);
    let constructed = constructed_receiver(receiver.trim_end())?;
    Some((paren, constructed))
}

/// The receiver of the first `.<callee>(` occurrence in `text`, with the
/// byte index of its argument-list paren.
fn method_call_site(text: &str, callee_name: &str) -> Option<(usize, MethodReceiver)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let needle = format!(".{callee_name}(");
    let mut search = 0usize;
    while let Some(relative) = masked[search..].find(&needle) {
        let dot = search + relative;
        let paren = dot + needle.len() - 1;
        let receiver = masked[..dot].trim_end();
        if receiver_ends_with_self(receiver) {
            return Some((paren, MethodReceiver::SelfReceiver));
        }
        if let Some(constructed) = constructed_receiver(receiver) {
            return Some((paren, constructed));
        }
        search = dot + 1;
    }
    None
}

/// Whether `receiver` in `caller` denotes a value of `callee_type`:
/// identity is the shared impl type, never the bare name (#5352).
fn receiver_binds_to_type(
    caller: &FunctionSummary,
    receiver: &MethodReceiver,
    callee_type: &str,
) -> bool {
    match receiver {
        MethodReceiver::SelfReceiver => impl_self_type(caller).as_deref() == Some(callee_type),
        MethodReceiver::Constructed(ty) => ty == callee_type,
    }
}

/// Whether `caller` may invoke the method `callee` at this receiver:
/// identity is the shared impl type, never the bare name (#5352).
fn method_site_binds(
    caller: &FunctionSummary,
    callee: &FunctionSummary,
    receiver: &MethodReceiver,
) -> bool {
    let Some(callee_type) = impl_self_type(callee) else {
        return false;
    };
    receiver_binds_to_type(caller, receiver, &callee_type)
}

/// The call sites in `caller` that invoke `callee_name`, with their
/// split argument texts. `None` when a call text cannot be split.
pub(crate) fn call_sites(
    caller: &FunctionSummary,
    callee_name: &str,
    index: &RustIndex,
) -> Option<Vec<(String, Vec<String>)>> {
    let mut sites = Vec::new();
    // The unique callee the chain resolver already admitted by name;
    // a method callee additionally needs impl identity at the site.
    let callee = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name);
    for call in &caller.calls {
        if call.name != callee_name {
            continue;
        }
        // #3296 review B1: a method call (`word.validate()`) or a
        // path-qualified invocation (`internal::inner(..)`) is recorded
        // under the bare callee name, and name identity is not callee
        // identity. Only a direct free-function call site may bind.
        if is_direct_call_site(&call.text, callee_name) {
            let arguments = split_call_arguments_text(&call.text, callee_name)?;
            sites.push((call.text.to_string(), arguments));
            continue;
        }
        // #5352: a `self.` hop inside the callee's own impl, or a call
        // on a value constructed from the callee's type, binds by impl
        // identity. Any other receiver stays unbound (fail closed).
        let Some(callee) = callee else { continue };
        let Some((paren, receiver)) = method_call_site(&call.text, callee_name)
            .or_else(|| own_line_method_site(caller, call, callee_name))
        else {
            continue;
        };
        if !method_site_binds(caller, callee, &receiver) {
            continue;
        }
        // A constructed receiver binds by bare type name, so a file that
        // imports that name may mean another module's (or crate's) type.
        if let MethodReceiver::Constructed(ty) = &receiver
            && index
                .files()
                .get(&caller.file)
                .is_none_or(|facts| super::activation::name_imported_in_file(&facts.source, ty))
        {
            continue;
        }
        let arguments = split_call_arguments_at_paren(&call.text, paren)?;
        sites.push((call.text.to_string(), arguments));
    }
    (!sites.is_empty()).then_some(sites)
}

/// Byte index of the `(` that opens a direct free-function call of
/// `callee_name`: the first `callee(` occurrence at a token boundary that
/// is preceded by neither a receiver (`.`), a path qualifier (`:`), nor an
/// identifier character. Later occurrences are examined when an earlier one
/// is shadowed (e.g. `my_inner(2); inner(1)` still resolves the direct
/// `inner(1)` site). `None` when no occurrence qualifies.
fn direct_call_paren(text: &str, callee_name: &str) -> Option<usize> {
    let needle = format!("{callee_name}(");
    let mut search = 0usize;
    while let Some(relative) = text[search..].find(&needle) {
        let at = search + relative;
        let direct = match text[..at].chars().next_back() {
            None => true,
            Some(before) => {
                !before.is_ascii_alphanumeric() && before != '_' && before != '.' && before != ':'
            }
        };
        if direct {
            return Some(at);
        }
        // Step by the first char's width so a non-ASCII callee name never
        // leaves `search` inside a multibyte char.
        search = at + needle.chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Whether `text` invokes `callee_name` as a direct free-function call:
/// the callee occurrence is at a token boundary and is preceded by
/// neither a receiver (`.`) nor a path qualifier (`::`).
pub(crate) fn is_direct_call_site(text: &str, callee_name: &str) -> bool {
    direct_call_paren(text, callee_name).is_some()
}

/// Split a call's argument texts, quote- and nesting-aware.
pub(crate) fn split_call_arguments_text(text: &str, callee_name: &str) -> Option<Vec<String>> {
    let open = direct_call_paren(text, callee_name)?;
    let after = &text[open + callee_name.len() + 1..];
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut literal: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (at, character) in after.char_indices() {
        if let Some(quote) = literal {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                literal = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => literal = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => {
                if depth == 0 {
                    let last = after[start..at].trim();
                    if !last.is_empty() {
                        arguments.push(last.to_string());
                    }
                    return Some(arguments);
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                let argument = after[start..at].trim();
                if !argument.is_empty() {
                    arguments.push(argument.to_string());
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// Split the argument texts of the call whose argument list opens at
/// byte `open_paren` in `text` (the method-call form of
/// [`split_call_arguments_text`]).
fn split_call_arguments_at_paren(text: &str, open_paren: usize) -> Option<Vec<String>> {
    let after = &text[open_paren + 1..];
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut literal: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (at, character) in after.char_indices() {
        if let Some(quote) = literal {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                literal = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => literal = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => {
                if depth == 0 {
                    let last = after[start..at].trim();
                    if !last.is_empty() {
                        arguments.push(last.to_string());
                    }
                    return Some(arguments);
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                let argument = after[start..at].trim();
                if !argument.is_empty() {
                    arguments.push(argument.to_string());
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// Resolve the helper chain above `callee_name`, one hop at a time.
/// `visited` carries the chain's names so a cycle stops with the
/// recursion edge named. The result always names either the resolved
/// hops or the exact stop edge.
pub(crate) fn resolve_chain(
    callee_name: &str,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let stopped = |edge: String| HelperChain {
        hops: Vec::new(),
        stop_above: Some(edge),
    };
    if !workspace_complete {
        return stopped(
            "helper chain requires a workspace-complete index (the analysis mode indexed a subset)"
                .to_string(),
        );
    }
    if visited.len() >= MAX_HELPER_HOPS {
        return stopped(format!(
            "helper chain from `{callee_name}` exceeds the {MAX_HELPER_HOPS}-hop bound"
        ));
    }
    if !callee_is_unique(callee_name, index) {
        return stopped(uniqueness_stop_edge(callee_name));
    }
    if visited.contains(&callee_name.to_string()) {
        return stopped(format!(
            "recursion through helper `{callee_name}` at the transfer bound"
        ));
    }
    let callers = chain_callers(callee_name, index);
    if callers.is_empty() {
        // #6614: a unique local-macro identifier argument is the only
        // caller edge; it carries reach, never a forwarded result.
        let Some((caller, call_text)) = macro_argument::macro_argument_caller(callee_name, index)
        else {
            return stopped(format!("no static caller found for helper `{callee_name}`"));
        };
        let hop = HelperHop {
            caller: caller.clone(),
            call_text,
            arguments: Vec::new(),
            receiver: None,
            through_macro: true,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: transparent_macro_name_rebound(&caller.body, index),
            verified_macro_roots: audited_macro_roots::verified_macro_roots(caller, index),
            diverging_handlers: diverging_handlers(caller, callee_name, index),
        };
        return extend_chain(hop, callee_name, index, workspace_complete, visited);
    }
    if callers.len() > 1 {
        return resolve_multi_caller(callee_name, &callers, index, workspace_complete, visited);
    }
    chain_through_caller(callers[0], callee_name, index, workspace_complete, visited)
}

/// Repo boundary pairing may independently inspect one wrapper even when a
/// test also calls the owner directly. This does not change the global chain:
/// the pairing consumer must still establish the test's wrapper binding,
/// forwarded result and boundary row on the same assertion.
pub(crate) fn resolve_repo_boundary_chain(callee_name: &str, index: &RustIndex) -> HelperChain {
    let refused = || HelperChain {
        hops: Vec::new(),
        stop_above: Some("repo boundary wrapper identity is unestablished".into()),
    };
    if !callee_is_unique(callee_name, index) {
        return refused();
    }
    let Some(owner) = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name)
    else {
        return refused();
    };
    let callers = chain_callers(callee_name, index);
    let mut production = callers
        .iter()
        .copied()
        .filter(|caller| !caller.source_role.registers_executable_test());
    let (Some(caller), None) = (production.next(), production.next()) else {
        return refused();
    };
    if caller.file != owner.file {
        return refused();
    }
    // Prove the bare same-file edge with the parser-backed scope owner and
    // its production-item/cfg and local-binding gates. No name-only fallback.
    let synthetic = crate::analysis::rust_index::TestSummary {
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
    };
    let syntax = super::owner_pin::OwnerPinSyntax::default();
    if !super::owner_pin::same_file_free_helper_call_reaches_owner(
        &synthetic, owner, None, index, &syntax,
    ) || !super::owner_pin::targeted_free_call_reaches_owner(
        &synthetic, owner, None, index, &syntax,
    ) {
        return refused();
    }
    // Bind only this parser-established edge. Do not ask the global resolver to
    // infer uniqueness or higher callers from a partial workspace.
    let Some(sites) = call_sites(caller, callee_name, index) else {
        return refused();
    };
    let [(call_text, arguments)] = sites.as_slice() else {
        return refused();
    };
    HelperChain {
        hops: vec![HelperHop {
            caller: caller.clone(),
            call_text: call_text.clone(),
            arguments: arguments.clone(),
            receiver: None,
            multi_site: false,
            through_macro: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: transparent_macro_name_rebound(&caller.body, index),
            verified_macro_roots: audited_macro_roots::verified_macro_roots(caller, index),
            diverging_handlers: diverging_handlers(caller, callee_name, index),
        }],
        stop_above: Some("repo pairing proves only this same-file edge".into()),
    }
}

/// How many direct calls of `callee_name` one recorded call text holds: a
/// whole-word name followed by `(` or a turbofish `::<` (#14918). Over-counting (a nested
/// `f(f(x))`) only makes the hop reach-only, which binds less.
fn direct_call_count(text: &str, callee_name: &str) -> usize {
    // Call-shaped text in a string or comment is not a call.
    let text = crate::analysis::language::mask_rust_comments_and_strings(text);
    let text = text.as_str();
    let bytes = text.as_bytes();
    text.match_indices(callee_name)
        .filter(|(start, _)| {
            let end = start + callee_name.len();
            // A single `.` marks a method receiver; a range `..` does not.
            let method_dot =
                *start > 0 && bytes[start - 1] == b'.' && (*start < 2 || bytes[start - 2] != b'.');
            let word_start = !method_dot
                && (*start == 0
                    || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_'));
            let after = text[end..].trim_start();
            word_start && (after.starts_with('(') || after.starts_with("::<"))
        })
        .count()
}

/// The most callers [`resolve_multi_caller`] binds one by one (#9329). A
/// callee with more direct callers declines as before.
const MAX_MULTI_CALLER_BINDINGS: usize = 8;

/// A callee with more than one direct caller (#9329). The chain binds per
/// resolvable caller: each caller is resolved on its own, and the chain is
/// the one caller a test actually reaches. A caller no test reaches
/// contributes nothing, so `Display::fmt` calling the same formatter as
/// `to_string_as` neither binds nor blocks.
///
/// Fail closed: the chain declines, with the multi-caller edge named, when
/// no caller is reached, when two callers are both reached (the tests'
/// call path to the callee is ambiguous), or when the callee has more than
/// [`MAX_MULTI_CALLER_BINDINGS`] callers. A reached caller whose hop does
/// not bind carries its own stop edge instead of a chain.
fn resolve_multi_caller(
    callee_name: &str,
    callers: &[&FunctionSummary],
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let declined = |detail: &str| HelperChain {
        hops: Vec::new(),
        stop_above: Some(format!(
            "callee `{callee_name}` has {} callers; multi-caller binding is not transferred at this bound{detail}",
            callers.len()
        )),
    };
    if callers.len() > MAX_MULTI_CALLER_BINDINGS {
        return declined("");
    }
    let mut reached: Vec<(HelperChain, bool)> = Vec::new();
    for caller in callers {
        let chain = chain_through_caller(caller, callee_name, index, workspace_complete, visited);
        let mut entries: Vec<String> = vec![caller.name.clone()];
        let above = if chain.hops.is_empty() {
            let mut next_visited = visited.to_vec();
            next_visited.push(callee_name.to_string());
            resolve_chain(&caller.name, index, workspace_complete, &next_visited).hops
        } else {
            chain.hops.clone()
        };
        entries.extend(above.iter().map(|hop| hop.caller.name.clone()));
        // A test that calls the callee itself reaches it by a path of its
        // own, so it counts as reached (a test is never a hop).
        let is_test = caller.source_role.registers_executable_test();
        if is_test || tests_call_any(index, &entries) {
            reached.push((chain, is_test));
        }
    }
    // #11401: a test that calls the owner directly reaches it by a path of
    // its own and says nothing about which function a test in another crate
    // enters through. When exactly one non-test caller is reached and its
    // chain crosses a crate edge, that chain stands; the direct test keeps its
    // own relation and rows. Any other mix stays ambiguous, as before.
    let mut non_test = reached.iter().filter(|(_, is_test)| !is_test);
    if let (Some((chain, _)), None) = (non_test.next(), non_test.next())
        && chain.hops.iter().any(|hop| hop.crate_qualifier.is_some())
    {
        return chain.clone();
    }
    let mut reached: Vec<HelperChain> = reached.into_iter().map(|(chain, _)| chain).collect();
    match reached.len() {
        0 => declined("; no related test reaches any of them"),
        1 => reached.remove(0),
        _ => declined("; related tests reach more than one of them"),
    }
}

/// Whether any test in the index calls one of `names` (by call-fact name; a
/// same-named method call counts, which only makes the caller look reached).
fn tests_call_any(index: &RustIndex, names: &[String]) -> bool {
    index
        .tests()
        .iter()
        .any(|test| test.calls.iter().any(|call| names.contains(&call.name)))
}

/// The chain through one `caller` of `callee_name`: a direct free call, or
/// the method hop, then whatever resolves above `caller`.
fn chain_through_caller(
    caller: &FunctionSummary,
    callee_name: &str,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let stopped = |edge: String| HelperChain {
        hops: Vec::new(),
        stop_above: Some(edge),
    };
    let Some(sites) = call_sites(caller, callee_name, index) else {
        // #9329: not a direct free call. A receiver call of a unique
        // inherent method on the caller's own typed parameter is the one
        // other shape that binds.
        if let Some(hop) = method_hop(caller, callee_name, index) {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        // #8999: a call spelled through an own-crate module path that
        // resolves to the callee's module.
        if let Some(hop) = qualified_hop::qualified_free_hop(caller, callee_name, index) {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        // #11401: a call spelled through another workspace crate that the
        // caller's manifest depends on.
        if let Some(hop) = cross_crate_hop::cross_crate_free_hop(caller, callee_name, index) {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        // #8387: an integration-test helper's call spelled through the
        // package's own library name.
        if let Some(hop) = own_crate_test_hop::own_crate_test_helper_hop(caller, callee_name, index)
        {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        return stopped(format!(
            "call site for `{callee_name}` in `{}` is not statically splittable",
            caller.name
        ));
    };
    // #11401: a bare call between two different member packages is not callee
    // identity (the name may come from a crate the workspace does not hold);
    // only the call spelled through the dependency's name binds across the
    // crate edge.
    if crosses_member_packages(caller, callee_name, index) {
        // #11401: unless the caller's file imports the callee by name from the
        // one dependency crate that holds it.
        if let Some(hop) =
            cross_crate_hop::cross_crate_imported_free_hop(caller, callee_name, index, &sites)
        {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        return stopped(format!(
            "call of `{callee_name}` in `{}` crosses to another workspace package without being spelled through its dependency name",
            caller.name
        ));
    }
    // #14918: several direct sites in the one caller still carry reach (a
    // test that runs the caller runs the callee). No site's arguments stand
    // for the others, so the hop is reach only and binds no rows.
    // A line holding two calls (`Ok((number(a)?, number(b)?))`) is one
    // recorded site; counting each direct call keeps it from binding only
    // the first call's arguments.
    let multi_site = sites.len() > 1
        || sites
            .first()
            .is_some_and(|(text, _)| direct_call_count(text, callee_name) > 1);
    // Only a production caller carries multi-site reach: a test or test
    // helper that calls the owner several times already relates to it
    // directly, and a hop through it would displace that direct evidence.
    // Only the hop directly above the owner may be multi-site: higher up, a
    // reach-only hop would make every whole-chain binding and pinning gate
    // refuse the single-site hops below it, which bind on their own.
    // A caller that rebinds the helper's name (a closure, a nested item or a
    // `use`) may call that binding instead; multi-site reach needs the bare
    // name to mean the helper.
    if multi_site
        && (caller.source_role != crate::analysis::facts::FunctionSourceRole::Production
            || !visited.is_empty()
            || caller_body_rebinds_free_callee_name(&caller.body, callee_name))
    {
        return stopped(format!(
            "helper `{callee_name}` is called more than once in `{}`; multi-site binding is not transferred at this bound",
            caller.name
        ));
    }
    let (call_text, arguments) = sites[0].clone();
    let arguments = if multi_site { Vec::new() } else { arguments };
    let hop = HelperHop {
        caller: caller.clone(),
        call_text,
        arguments,
        receiver: None,
        through_macro: false,
        multi_site,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: diverging_handlers(caller, callee_name, index),
    };
    extend_chain(hop, callee_name, index, workspace_complete, visited)
}

/// Whether `caller` and the one function named `callee_name` are items of two
/// different member packages (both under a package directory). The root
/// package has no member prefix and is never counted here, so the existing
/// root-to-member reading is unchanged.
fn crosses_member_packages(caller: &FunctionSummary, callee_name: &str, index: &RustIndex) -> bool {
    let Some(caller_package) = super::related_tests::package_prefix(&caller.file) else {
        return false;
    };
    index
        .functions()
        .iter()
        .find(|function| function.name == callee_name)
        .and_then(|callee| super::related_tests::package_prefix(&callee.file))
        .is_some_and(|callee_package| callee_package != caller_package)
}

/// The callers [`resolve_chain`] counts for `callee_name` (#9329). It is
/// [`direct_callers`], except that when the callee is a module-level free
/// function a function whose only mentions of the name are receiver calls
/// (`expected.to_string()`) is not a caller: a method call can never resolve
/// to a free function, so it neither binds nor makes the callee multi-caller.
/// A callee whose container is not established keeps every caller.
///
/// #15932: a function in an integration-test crate is not a caller of a
/// callee its crate does not export either. Its call of the name runs
/// another function (`std::thread::sleep` beside a crate-private `sleep`),
/// so it neither binds nor makes the callee multi-caller.
///
/// #16078: a test whose every call of the name is spelled through another
/// crate (`pricing::discount(..)` beside the workspace `discount`) is not a
/// caller either, so it neither binds nor makes the callee multi-caller.
fn chain_callers<'a>(callee_name: &str, index: &'a RustIndex) -> Vec<&'a FunctionSummary> {
    let callee = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name);
    let callee_is_free = callee.is_some_and(|function| {
        function.item.container == crate::analysis::facts::FunctionContainer::Free
    });
    let callee_is_crate_private = std::cell::OnceCell::new();
    // One pass over the tests, taken only when a free callee has a caller.
    let tests_by_site = std::cell::OnceCell::new();
    direct_callers(callee_name, index)
        .into_iter()
        .filter(|caller| {
            !callee_is_free
                || caller
                    .calls
                    .iter()
                    .filter(|call| call.name == callee_name)
                    .any(|call| !mentions_only_as_receiver_call(&call.text, callee_name))
        })
        .filter(|caller| {
            !(super::call_identity::is_plain_integration_test_file(index, &caller.file)
                && *callee_is_crate_private.get_or_init(|| {
                    callee.is_some_and(|callee| {
                        super::call_identity::owner_is_private_to_its_crate(index, callee)
                    })
                }))
        })
        .filter(|caller| {
            !callee.is_some_and(|callee| {
                callee_is_free
                    && tests_by_site
                        .get_or_init(|| {
                            index
                                .tests()
                                .iter()
                                .map(|test| {
                                    ((test.file.as_path(), test.start_line, &*test.name), test)
                                })
                                .collect::<std::collections::HashMap<_, _>>()
                        })
                        .get(&(caller.file.as_path(), caller.start_line, &*caller.name))
                        .is_some_and(|test| {
                            super::call_identity::test_calls_only_name_other_crates(
                                index, callee, test,
                            )
                        })
            })
        })
        .collect()
}

/// Whether every token-boundary mention of `name` in `text` is a receiver
/// call (`.name(`). Zero mentions answers `false`, so an unreadable call text
/// (a turbofish, a macro) keeps its caller.
pub(crate) fn mentions_only_as_receiver_call(text: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut mentions = 0usize;
    for (at, _) in masked.match_indices(name) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        mentions += 1;
        if !masked[..at].trim_end().ends_with('.') {
            return false;
        }
    }
    mentions > 0
}

/// Whether any hop of `chain` is a method hop (#9329).
pub(crate) fn chain_has_method_hop(chain: &HelperChain) -> bool {
    chain.hops.iter().any(|hop| hop.receiver.is_some())
}

/// #9638: whether `test` enters `chain` through a receiver call of a hop
/// caller that is a method (`pool.grow(8)` for `fn grow(&mut self, ..) {
/// self.try_grow(..) }`), the form the free-call test in `find_related_tests`
/// cannot see. Every condition fails closed.
///
/// Checked here, each pinned by a `helper_wrapper_reach` negative:
///
/// - the entry is an inherent method (`impl Type`, not a trait impl) whose
///   first parameter text is `self`, `&self` or `&mut self` (so an associated fn without a receiver is refused), in production source
///   (no evidence role, no `#[cfg(test)]` item or impl);
/// - no hop from the owner up to the entry goes through a macro argument;
/// - the test's only mentions of the name are receiver calls (never a path
///   call or function value) that no test-local binding shadows;
/// - every receiver is established as a value of the entry's own impl type: a
///   `let` the test binds only to that type's constructor or struct literal,
///   or an inline constructor, read by the owner-pin receiver reader. A std
///   or external receiver, a parameter, a rebound name or a foreign import of
///   the type never relates the test (`Vec::len` is not a forwarder `len`).
///
/// Not decided here (upstream chain construction, not pinned by a negative in
/// this rule): that the entry is the one workspace function of its name and
/// that each hop is a direct or identity-bound `self.` call. The in-package
/// condition is applied by `find_related_tests`, and a test in another
/// package is refused end to end (`forwarder_method_called_from_another_package_is_not_related`),
/// though no single guard of it is mutation-pinned.
///
/// This only relates the test. Whether the entry's result reaches an oracle
/// is still decided by the forwarding rules, which refuse a method entry
/// they cannot read.
pub(crate) fn test_calls_method_entry(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    chain: &HelperChain,
) -> bool {
    use crate::analysis::facts::FunctionContainer;
    chain.hops.iter().enumerate().any(|(at, hop)| {
        let entry = &hop.caller;
        matches!(entry.item.container, FunctionContainer::Inherent { .. })
            && !entry.source_role.is_evidence_role()
            && chain.hops[..=at]
                .iter()
                // #14918: a multi-site hop is a real call, so it carries this
                // reach; only an unexpanded macro hop is refused here.
                .all(|below| !below.through_macro && !below.module_qualified)
            && super::activation::signature_parameter_texts(entry)
                .first()
                .is_some_and(|first| matches!(first.trim(), "self" | "&self" | "&mut self"))
            && !entry
                .attrs
                .iter()
                .chain(&entry.impl_attrs)
                .any(|attr| attr.replace(' ', "").contains("cfg(test)"))
            && test.calls.iter().any(|call| {
                call.name == entry.name
                    && mentions_only_as_receiver_call(&call.text, &entry.name)
                    && !test_call_is_shadowed(index, test, &entry.name, call.line)
                    && receivers_are_entry_type(index, test, entry, &call.text)
            })
    })
}

/// #9638 (false-credit review F1): every `.<entry>(` on the call line has a
/// receiver the test built as a value of the entry's own impl type.
/// A receiver whose type is not established (`vec![1].len()`, a `HashSet`, a
/// `String`, an iterator, a parameter or field) never relates the test: a
/// method name alone is not type identity. Reads the owner-pin receiver
/// reader, which also refuses a foreign or aliased import of the type.
pub(in crate::analysis) fn receivers_are_entry_type(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    line: &str,
) -> bool {
    let Some(entry_type) = impl_self_type(entry) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    let needle = format!(".{}(", entry.name);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mentions = masked
        .match_indices(entry.name.as_str())
        .filter(|(at, _)| {
            !masked[..*at].chars().next_back().is_some_and(is_word)
                && !masked[at + entry.name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
        .count();
    let dots: Vec<usize> = masked.match_indices(&needle).map(|(at, _)| at).collect();
    if dots.is_empty() || dots.len() != mentions {
        return false;
    }
    let scope = super::owner_pin::OwnerScope::new(&entry.name, entry.start_line, &entry.file);
    dots.into_iter().all(|dot| {
        receiver_expression(&masked, dot)
            .and_then(|receiver| {
                super::owner_pin::test_receiver_named_type(test, &receiver, scope, index)
            })
            .is_some_and(|named| named == entry_type)
    })
}

/// The receiver expression ending at the `.` at `dot`: an identifier, or a
/// bracketed constructor (`Pool::default()`, `Pool { .. }`) with its type
/// path. `None` for a field or chained receiver (`a.b.grow(..)`,
/// `make().grow(..)` is a call head, read as `make()`), which is not read.
fn receiver_expression(masked: &str, dot: usize) -> Option<String> {
    let before = masked[..dot].trim_end();
    let is_path = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':';
    let last = before.chars().next_back()?;
    let start = if last == ')' || last == '}' {
        let (open, close) = if last == ')' { ('(', ')') } else { ('{', '}') };
        let mut depth = 0usize;
        let mut opener = None;
        for (at, ch) in before.char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    opener = Some(at);
                    break;
                }
            }
        }
        let opener = opener?;
        let head = before[..opener].trim_end();
        let head_len = head
            .chars()
            .rev()
            .take_while(|ch| is_path(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        if head_len == 0 {
            return None;
        }
        head.len() - head_len
    } else if last.is_ascii_alphanumeric() || last == '_' {
        before.len()
            - before
                .chars()
                .rev()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .map(char::len_utf8)
                .sum::<usize>()
    } else {
        return None;
    };
    if masked[..start].trim_end().ends_with('.') {
        return None;
    }
    Some(before[start..].to_string())
}

/// The receiver self forms a method hop admits. `&mut self` is refused: the
/// method may change a field before it reaches the owner, so the receiver
/// value the test built is no longer the value the owner sees.
fn is_plain_self_receiver(parameter: &str) -> bool {
    matches!(parameter.trim(), "self" | "&self")
}

/// #9329: the hop from `caller` into the unique inherent method
/// `callee_name` when the call is `<ident>.<callee>(args)`. Every condition
/// fails closed (`None` keeps the pre-existing "not statically splittable"
/// stop):
///
/// - the callee is the one function of that name, declared in an inherent
///   `impl <Type>` for a plain single-segment `Type` and taking exactly
///   `self` or `&self` first;
/// - the caller mentions the callee exactly once, as `<ident>.<callee>(..)`
///   with `<ident>` a plain identifier not itself a field, path or call
///   result;
/// - `<ident>` is one of the caller's own parameters, declared as exactly
///   `Type`, `&Type` or `&mut Type` (a generic, `impl Trait` or other type
///   declines), and the caller does not rebind it;
/// - the file the caller lives in does not `use`-import the name `Type`
///   (the same-named type might not be the impl's).
fn method_hop(caller: &FunctionSummary, callee_name: &str, index: &RustIndex) -> Option<HelperHop> {
    use crate::analysis::facts::FunctionContainer;
    let mut candidates = index
        .functions()
        .iter()
        .filter(|function| function.name == callee_name);
    let callee = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let FunctionContainer::Inherent { self_ty } = &callee.item.container else {
        return None;
    };
    if !callee.item.has_self_param || !is_identifier(self_ty) {
        return None;
    }
    let callee_signature = super::activation::signature_parameter_texts(callee);
    if !callee_signature
        .first()
        .is_some_and(|first| is_plain_self_receiver(first))
    {
        return None;
    }
    let mut call_facts = caller.calls.iter().filter(|call| call.name == callee_name);
    let call = call_facts.next()?;
    if call_facts.next().is_some() {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
    if masked.len() != call.text.len() {
        return None;
    }
    // A non-ASCII char continues an identifier (`größe`, `р`): it is a word
    // char here, so a receiver or a longer name spelled with one stays whole
    // and is declined below as a non-plain identifier.
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || !ch.is_ascii();
    let mentions: Vec<usize> = masked
        .match_indices(callee_name)
        .map(|(at, _)| at)
        .filter(|at| {
            !masked[..*at].chars().next_back().is_some_and(is_word)
                && !masked[at + callee_name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
        .collect();
    let [at] = mentions.as_slice() else {
        return None;
    };
    let at = *at;
    if !masked[at + callee_name.len()..].starts_with('(') {
        return None;
    }
    let before = masked[..at].strip_suffix('.')?;
    // `is_word` holds every non-ASCII char, so the char found here is ASCII
    // and one byte wide.
    let receiver_start = before
        .rfind(|ch: char| !is_word(ch))
        .map_or(0, |found| found + 1);
    let receiver = &before[receiver_start..];
    if receiver.is_empty()
        || !is_identifier(receiver)
        || receiver
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit())
        || receiver == "self"
        || receiver == "_"
        || matches!(
            before[..receiver_start].chars().next_back(),
            Some('.' | ':')
        )
    {
        return None;
    }
    let declared_type = super::activation::signature_parameter_texts(caller)
        .into_iter()
        .find_map(|parameter| {
            let (name, declared) = parameter.split_once(':')?;
            (name.trim() == receiver).then(|| declared.trim().to_string())
        })?;
    // Exactly `Type`, `&Type` or `&mut Type`; nothing else (a lifetime, a
    // generic, `impl Trait`, a path) is the same type by this text.
    let declared_base = declared_type
        .strip_prefix('&')
        .map_or(declared_type.as_str(), |rest| {
            let rest = rest.trim_start();
            match rest.strip_prefix("mut") {
                Some(after) if after.starts_with(char::is_whitespace) => after.trim_start(),
                _ => rest,
            }
        });
    if declared_base != self_ty.as_str() || caller_rebinds_parameter(&caller.body, receiver) {
        return None;
    }
    if index
        .files()
        .get(&caller.file)
        .is_none_or(|facts| super::activation::name_imported_in_file(&facts.source, self_ty))
    {
        return None;
    }
    let arguments = split_call_arguments_text(&call.text[at..], callee_name)?;
    Some(HelperHop {
        caller: caller.clone(),
        call_text: call.text.to_string(),
        arguments,
        receiver: Some(HopReceiver {
            name: receiver.to_string(),
            binding: ReceiverBinding::Parameter,
        }),
        through_macro: false,
        multi_site: false,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: diverging_handlers(caller, callee_name, index),
    })
}

/// Resolve the chain above `hop`'s caller and put `hop` beneath it.
fn extend_chain(
    hop: HelperHop,
    callee_name: &str,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let caller = &hop.caller;
    let mut next_visited = visited.to_vec();
    next_visited.push(callee_name.to_string());
    let HelperChain {
        mut hops,
        stop_above,
    } = resolve_chain(&caller.name, index, workspace_complete, &next_visited);
    // #3296 review M2: tests are ordinary functions in the index, so
    // the chain must never climb into a test body — the entry a test
    // can call directly is the topmost production caller.
    // #9329: the one evidence-role caller kept is a `#[cfg(test)]` helper
    // that makes the method hop's receiver call on its own typed parameter
    // (`fn assert_to_string(.., b: ByteSize, ..) { .. b.to_string_as(si) }`):
    // tests call that helper with the receiver's value, so it is the entry
    // that carries the rows. Test functions themselves are still popped.
    while hops.last().is_some_and(|top| {
        top.caller.source_role.is_evidence_role()
            && !(top.receiver.is_some()
                && top.caller.source_role
                    == crate::analysis::facts::FunctionSourceRole::CfgTestModule)
    }) {
        hops.pop();
    }
    let mut resolved = vec![hop];
    resolved.append(&mut hops);
    HelperChain {
        hops: resolved,
        stop_above,
    }
}

/// Whether a test reaches `callee_name` through a bounded helper chain
/// (the relation stage's question): the test calls some resolved hop's
/// caller directly. The relation stage resolves the chain once per
/// probe and checks the calls itself (#3296 review M1); this query
/// stays as the unit-test surface for the reach question.
#[cfg_attr(not(test), allow(dead_code, reason = "unit-test query surface"))]
pub(crate) fn test_reaches_through_chain(
    test_calls: &[CallFact],
    callee_name: &str,
    index: &RustIndex,
    workspace_complete: bool,
) -> Option<HelperChain> {
    let chain = resolve_chain(callee_name, index, workspace_complete, &[]);
    if chain.hops.is_empty() {
        return None;
    }
    let reached = test_calls
        .iter()
        .any(|call| chain.hops.iter().any(|hop| hop.caller.name == call.name));
    reached.then_some(chain)
}

/// Whether `body` opens a raw string (`r"`, `r#"`, `br"`, `cr##"`). The
/// `r` must start the token: the `r` ending an identifier or an ordinary
/// literal (`"other"`, `"user"`) is not an opener, and `r#parse` is a raw
/// identifier, not a raw string. A literal that merely contains `r#"` still
/// matches, which only refuses (missed credit), never credits.
fn has_raw_string_opener(body: &str) -> bool {
    let bytes = body.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    bytes.iter().enumerate().any(|(index, &byte)| {
        if byte != b'r' {
            return false;
        }
        // A `b` or `c` prefix belongs to the opener, not to an identifier.
        let token_start = match index.checked_sub(1).map(|at| bytes[at]) {
            Some(b'b' | b'c') => index - 1,
            _ => index,
        };
        if token_start
            .checked_sub(1)
            .is_some_and(|at| is_ident(bytes[at]))
        {
            return false;
        }
        let mut next = index + 1;
        while bytes.get(next) == Some(&b'#') {
            next += 1;
        }
        bytes.get(next) == Some(&b'"')
    })
}

/// Evaluate a helper's return value over bound exact inputs (#3296,
/// the boolean/return predicate family). V1 supports a body whose
/// final expression is a bare binding established by simple single-line
/// `let` statements: the binding's initializer evaluates through the
/// #3295 families. A body with loops, inner calls, early returns, or
/// any other shape fails closed to `None`.
pub(crate) fn helper_return_value(
    helper: &FunctionSummary,
    inputs: &ExactInputs,
    eval: &HelperEval<'_>,
) -> Option<super::value_transfer::TypedValue> {
    // The bounded context refuses a repeated (helper, inputs) state (a
    // true cycle) and a path at the hop bound before any body shape is
    // considered.
    let eval = eval.enter(helper, inputs)?;
    // #3296: the scanner authority owns the literal-driven state-loop
    // shape first; the literal match-arm authority owns the string
    // `match` tail expression (and may resolve nested direct calls in
    // arm values through the same context); the let-chain evaluator
    // below keeps every other body (and stays the authority for
    // non-scanner tails).
    if let Some(value) = super::scanner_transfer::scanner_return_value(helper, inputs) {
        return Some(value);
    }
    if let Some(value) = super::match_transfer::match_return_value(helper, inputs, &eval) {
        return Some(value);
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&helper.body);
    let raw_lines: Vec<&str> = helper.body.lines().collect();
    let masked_lines: Vec<&str> = masked.lines().collect();
    if raw_lines.len() != masked_lines.len() {
        return None;
    }
    let mut bindings: Vec<(String, String)> = Vec::new();
    let mut tail: Option<String> = None;
    for (raw_line, masked_line) in raw_lines.iter().zip(masked_lines.iter()) {
        let trimmed = masked_line.trim();
        if trimmed.starts_with("let ") {
            if !trimmed.ends_with(';') {
                return None;
            }
            let (declared, _) = crate::analysis::language::changed_let_binding(trimmed)?;
            let (declared_raw, initializer) =
                crate::analysis::language::changed_let_binding(raw_line.trim())?;
            if declared != declared_raw {
                return None;
            }
            bindings.push((declared.to_string(), initializer.to_string()));
            continue;
        }
        let cleaned = trimmed.trim_end_matches(';').trim();
        // Masking blanks a string literal, so a line that is one whole
        // literal reads empty here; it is the tail, not a skipped line.
        if cleaned.is_empty() && strict_literal(raw_line.trim().trim_end_matches(';')).is_some() {
            // Masking also blanks the interior of a multi-line raw string,
            // and an `async` body or an early `return` makes the last
            // literal something other than the value the call yields.
            let word = |name: &str| {
                masked
                    .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .any(|token| token == name)
            };
            // A `;` makes it a discarded expression statement, not the
            // value the helper yields; the binding tail below decides.
            if raw_line.trim().ends_with(';') {
                continue;
            }
            if !super::match_transfer::is_single_literal(raw_line.trim().trim_end_matches(';'))
                || has_raw_string_opener(&helper.body)
                // Masking blanks block-comment text exactly like a string,
                // so a quoted line inside `/* ... */` would read as a tail.
                || helper.body.contains("/*")
                || word("async")
                || word("return")
                || tail.is_some()
            {
                return None;
            }
            if tail.is_some() {
                return None;
            }
            tail = Some(raw_line.trim().trim_end_matches(';').trim().to_string());
            continue;
        }
        if cleaned.is_empty()
            || cleaned.starts_with("//")
            || cleaned.starts_with('#')
            || cleaned.starts_with("pub ")
            || cleaned.starts_with("pub(")
            || cleaned.starts_with("fn ")
            || cleaned.starts_with("async ")
            || cleaned.starts_with("const ")
            || cleaned.starts_with("unsafe ")
            || cleaned.starts_with('}')
            || cleaned.starts_with("return ")
        {
            continue;
        }
        if tail.is_some() {
            return None;
        }
        tail = Some(raw_line.trim().trim_end_matches(';').trim().to_string());
    }
    let tail = tail?;
    // A helper whose tail is one strict literal returns it whatever its
    // inputs are (`fn pick(_kind: &str) -> &'static str { "alpha" }`).
    // Only a whole-token literal counts, so no operation is evaluated.
    if let Some(literal) =
        strict_literal(&tail).filter(|text| super::match_transfer::is_single_literal(text))
    {
        return match super::value_transfer::evaluate_initializer(&literal, inputs) {
            super::value_transfer::EvalOutcome::Exact { value, .. } => Some(value),
            _ => None,
        };
    }
    let is_identifier = !tail.is_empty()
        && tail
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && tail
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !is_identifier {
        return None;
    }
    let initializer = bindings
        .iter()
        .rev()
        .find(|(name, _)| *name == tail)
        .map(|(_, initializer)| initializer.clone())?;
    match super::value_transfer::evaluate_initializer(&initializer, inputs) {
        super::value_transfer::EvalOutcome::Exact { value, .. } => Some(value),
        _ => None,
    }
}

/// The single-quote character, named so the strict literal parser does
/// not need an escaped char constant.
const CHAR_QUOTE: char = '\'';

fn char_quote() -> char {
    CHAR_QUOTE
}

/// Parse a call-site argument as a strict literal (#3296 review B2):
/// only a whole-token string, char, integer, or boolean literal counts.
/// An identifier like `a2` is a parameter reference, never the literal
/// `2` — the substring scanner must not fabricate values.
pub(crate) fn strict_literal(argument: &str) -> Option<String> {
    let trimmed = argument.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_string = trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2;
    let is_char =
        trimmed.starts_with(char_quote()) && trimmed.ends_with(char_quote()) && trimmed.len() >= 3;
    let is_integer = trimmed.chars().all(|ch| ch.is_ascii_digit());
    let is_boolean = trimmed == "true" || trimmed == "false";
    if !(is_string || is_char || is_integer || is_boolean) {
        return None;
    }
    Some(trimmed.to_string())
}

/// Whether a test's call of `callee` on absolute line `call_line` is
/// shadowed by a test-local `fn callee` (hoisted, defeats every line) or a
/// `let` binding naming it at or before the call (#6780 Devin review: a
/// `let order_discount = |_| 5;` closure never reaches the helper). The
/// authority follows the test file's producer, as for seam calls: parser
/// body facts on parser-backed files, the masked-body lexical scanners on
/// fallback files or files absent from the index.
///
/// #6780 round 5 (fail closed): the call also counts as shadowed when
/// `callee` names more than one workspace function (a same-named `fn` in
/// `mod tests` or in another test file), or when the test's file imports
/// another item under that name: a `use .. as <callee>` rename or a `use`
/// of `<callee>` from a foreign crate.
pub(crate) fn test_call_is_shadowed(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    callee: &str,
    call_line: usize,
) -> bool {
    test_call_is_shadowed_with(index, test, callee, call_line, &BTreeSet::new())
}

/// [`test_call_is_shadowed`] for a call of a chain entry: an integration
/// test of the entry's own package that imports the entry through that
/// package's library (`use app::checkout;` in `app/tests/`) is not a foreign
/// import, even when the workspace root is virtual and `package_names` holds
/// no member crate (#11401). The crate name comes from the manifests; a test
/// of another package, an entry outside a library root and an unreadable
/// manifest add nothing, so those imports still read foreign.
pub(crate) fn test_call_is_shadowed_for_entry(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    call_line: usize,
) -> bool {
    test_call_is_shadowed_with(
        index,
        test,
        &entry.name,
        call_line,
        &own_package_library_names(index, test, entry),
    )
}

/// The crate names through which `test` imports the library of `entry`'s
/// package, when `test` belongs to that same member package (#11401).
fn own_package_library_names(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
) -> BTreeSet<String> {
    let package = super::related_tests::package_prefix(&entry.file);
    if package.is_none()
        || package != super::related_tests::package_prefix(&test.file)
        || super::related_tests::path_is_absolute_form(&entry.file)
        || super::related_tests::path_is_absolute_form(&test.file)
    {
        return BTreeSet::new();
    }
    let Some(root) = super::owner_pin::target_root(&entry.file, index, &BTreeSet::new()) else {
        return BTreeSet::new();
    };
    index
        .member_crates
        .import_names(&test.file, &root)
        .into_iter()
        .collect()
}

fn test_call_is_shadowed_with(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    callee: &str,
    call_line: usize,
    own_package_crates: &BTreeSet<String>,
) -> bool {
    if !callee_is_unique_cached(callee, index) {
        return true;
    }
    let files = index.files();
    let file_facts = files.get(&test.file);
    let source: &str = match &file_facts {
        Some(facts) => &facts.source,
        None => test.body.as_str(),
    };
    let crate_names: std::borrow::Cow<'_, BTreeSet<String>> = if own_package_crates.is_empty() {
        std::borrow::Cow::Borrowed(&index.package_names)
    } else {
        std::borrow::Cow::Owned(
            index
                .package_names
                .iter()
                .chain(own_package_crates)
                .cloned()
                .collect(),
        )
    };
    if source_imports_foreign_entry_among(source, callee, &crate_names) {
        return true;
    }
    test_body_shadows_name(index, test, callee, call_line)
}

/// Whether a test-local closure, nested fn or binding named `name` is in
/// scope at `call_line`. Unlike `test_call_is_shadowed` it does not require
/// `name` to be a unique workspace function, so it also covers a tuple-struct
/// constructor such as `Size(..)` rebound by `let Size = |n| ..`.
pub(crate) fn test_body_shadows_name(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    name: &str,
    call_line: usize,
) -> bool {
    use crate::analysis::extract::ShadowAuthority;
    let callee = name;
    let files = index.files();
    let file_facts = files.get(&test.file);
    let parser_backed = file_facts
        .as_ref()
        .is_some_and(|facts| !facts.used_lexical_fallback);
    let body_line = call_line.saturating_sub(test.start_line);
    if parser_backed {
        ShadowAuthority::ParserBodyFacts {
            nested_fn_names: &test.nested_fn_names,
            let_bindings: &test.let_bindings,
        }
        .body_shadows_callee_at_line("", callee, body_line)
    } else {
        let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
        ShadowAuthority::LexicalMaskedBody.body_shadows_callee_at_line(&masked, callee, body_line)
    }
}

/// Stop token named when the owner is reached only through a chain whose
/// hops do not hand the owner's result to the entry's return (#6780).
pub(crate) const HELPER_RESULT_NOT_FORWARDED: &str = "helper_result_not_forwarded";

/// True when some related test reaches the owner through the helper chain
/// and none calls it directly: every oracle then observes a hop caller's
/// result, never the owner's own.
pub(crate) fn helper_only_reach(
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
) -> bool {
    use crate::domain::RelationReason;
    related_tests
        .iter()
        .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
        && !related_tests
            .iter()
            .any(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
}

/// Whether every hop of `chain` hands the result of its call straight to
/// its caller's return (#6694, #6672), so an exact oracle on the entry's
/// result can stand for an oracle on the owner's result.
///
/// Each hop's caller body must have no early `return` and no `?`, and its
/// tail expression must be either the hop call itself (`capped(value,
/// 10)`) or `if <call> { A } else { B }` / `if !<call> { A } else { B }`
/// with textually distinct branches. Any other shape — a discarded or
/// let-bound result, arithmetic on the result, an `else if` chain, a call
/// inside one branch, a `match` — answers `false` (fail closed): reach
/// still holds, but the entry's oracle is not paired with the owner's
/// boundary.
pub(crate) fn chain_forwards_owner_result(owner_name: &str, chain: &HelperChain) -> bool {
    hops_forward_owner_result(owner_name, &chain.hops)
}

/// Whether an exact assertion on the chain entry's result pins the
/// owner's returned value through the chain (#5352): the owner is
/// reached only through the chain, every observed hop forwards its
/// result, the test calls the entry (the top hop's caller) directly
/// and unshadowed, and the assertion holds exactly one entry call as
/// an operand. Identity is the resolved entry function, never a name
/// token alone; any other shape fails closed.
pub(crate) fn chain_entry_pin_admits(
    owner_name: &str,
    probe_expression: &str,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
    index: &RustIndex,
    (test, assertion): (
        &crate::analysis::facts::TestSummary,
        &crate::analysis::facts::OracleFact,
    ),
    identity: &std::cell::OnceCell<bool>,
) -> bool {
    use crate::domain::OracleKind;
    if !matches!(assertion.kind, OracleKind::ExactValue) || !helper_only_reach(related_tests) {
        return false;
    }
    // A comparison-shaped returned value (`items >= 10`) is a boundary
    // predicate in return-value clothing: an exact pin at a
    // non-boundary input does not discriminate it, and the predicate
    // probe's boundary pairing owns that decision.
    let masked_probe = crate::analysis::extract::mask_comments_and_strings(probe_expression);
    if ["==", "!=", ">=", "<="]
        .iter()
        .any(|op| masked_probe.contains(op))
    {
        return false;
    }
    // A bare `<` / `>` at depth 0 is a comparison too; `->`, `=>` and
    // turbofish `::<` are not.
    let bytes = masked_probe.as_bytes();
    let mut depth = 0usize;
    for (at, ch) in masked_probe.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '<' | '>' => {
                let prev = if at == 0 {
                    None
                } else {
                    bytes.get(at - 1).copied()
                };
                let next = bytes.get(at + 1).copied();
                let arrow = matches!((ch, prev), ('>', Some(b'-' | b'=')) | ('<', Some(b':')));
                if !arrow && next != Some(b'=') {
                    return false;
                }
            }
            _ => {}
        }
    }
    let Some(entry) = chain.hops.last() else {
        return false;
    };
    let entry_name = entry.caller.name.as_str();
    let calls_entry = test.calls.iter().any(|call| {
        call.name == entry_name
            && is_direct_call_site(&call.text, entry_name)
            && !test_call_is_shadowed_for_entry(index, test, &entry.caller, call.line)
    });
    // #9638: an integration test may name the entry through its own library
    // (`pkg::entry(..)`, `pkg::module::entry(..)`) with no `use`. The path is
    // the relation's own-crate spelling, established by the same authority that
    // relates the test to the chain, so the pin adds no second resolver.
    let qualified_entry = test.calls.iter().find_map(|call| {
        (call.name == entry_name
            && !test_call_is_shadowed_for_entry(index, test, &entry.caller, call.line))
        .then(|| {
            super::related_tests::own_crate_qualified_entry_path(
                index,
                test,
                &entry.caller,
                call.line,
            )
        })
        .flatten()
    });
    if !calls_entry && qualified_entry.is_none() {
        return false;
    }
    // Exactly one entry call in the assertion, and it is a whole operand
    // of the equality (after grouping only): a projection
    // (`entry(1) % 2`), a path-qualified foreign call (`other::entry(1)`)
    // or a buried call is not the observed result. The other operand must
    // not reach the entry (an expectation computed through it moves with
    // the owner's change), directly or through a test binding.
    let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
    let occurrences = masked.match_indices(entry_name).filter(|(at, _)| {
        let before_ok = masked[..*at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        before_ok
            && masked[at + entry_name.len()..]
                .trim_start()
                .starts_with('(')
    });
    if occurrences.count() != 1 {
        return false;
    }
    let Some(operands) = super::reveal::equality_operands(&assertion.text) else {
        return false;
    };
    let is_entry_operand = |operand: &str| {
        (calls_entry && operand_is_exact_call(operand, entry_name))
            || qualified_entry
                .as_deref()
                .is_some_and(|path| operand_is_exact_call(operand, path))
    };
    let expected = match (
        is_entry_operand(&operands[0]),
        is_entry_operand(&operands[1]),
    ) {
        (true, false) => &operands[1],
        (false, true) => &operands[0],
        _ => return false,
    };
    if super::owner_pin::expected_reaches_owner(test, &assertion.text, expected, entry_name) {
        return false;
    }
    // The entry pin is the method-hop claim (#5352), or a chain of free
    // direct calls whose bare-name identity is established (#9638). The
    // chain checks run last: they read whole source files, and the identity
    // answer is the same for every assertion of a probe (`identity` memoizes it).
    let every_hop_is_a_method_site = chain.hops.iter().enumerate().all(|(step, hop)| {
        hop_callee(chain, owner_name, step)
            .is_some_and(|callee| method_call_site(&hop.call_text, callee).is_some())
    });
    if !every_hop_is_a_method_site
        && !*identity.get_or_init(|| {
            free_call_chain_is_identity_bound(owner_name, chain, related_tests, index)
        })
    {
        return false;
    }
    chain_forwards_return_to_observed_hops(owner_name, chain, related_tests, index, identity)
}

/// Resolve a qualified entry spelling only for this assertion's whole-call
/// operand. A same-named call elsewhere in the test supplies no authority.
pub(in crate::analysis) fn assertion_bound_qualified_entry_path(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    assertion: &crate::analysis::facts::OracleFact,
    entry: &FunctionSummary,
) -> Option<String> {
    if !assertion.text.contains("::") {
        return None;
    }
    let operands = super::reveal::assertion_comparison_operands(&assertion.text)?;
    let last_line = assertion
        .line
        .checked_add(assertion.text.matches('\n').count())?;
    test.calls
        .iter()
        .filter(|call| {
            call.name == entry.name
                && (assertion.line..=last_line).contains(&call.line)
                && !test_call_is_shadowed_for_entry(index, test, entry, call.line)
        })
        .find_map(|call| {
            super::related_tests::own_crate_qualified_entry_path(index, test, entry, call.line)
                .filter(|path| {
                    path.contains("::")
                        && operands
                            .iter()
                            .any(|operand| operand_is_exact_call(operand, path))
                })
        })
}

/// Whether `operand` is exactly one call of the supplied callee spelling,
/// after grouping and `&`, with no operator or trailing projection. A
/// qualified spelling is used only after the caller establishes its binding.
pub(super) fn operand_is_exact_call(operand: &str, name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(operand);
    let mut text = masked.trim();
    loop {
        let stripped = text.strip_prefix('&').map(str::trim_start).or_else(|| {
            text.strip_prefix('(')
                .and_then(|inner| inner.strip_suffix(')'))
                .map(str::trim)
        });
        match stripped {
            Some(inner) if inner != text => text = inner,
            _ => break,
        }
    }
    let Some(rest) = text.strip_prefix(name) else {
        return false;
    };
    let rest = rest.trim_start();
    rest.starts_with('(') && matching_close(rest, 0).is_some_and(|close| close + 1 == rest.len())
}

/// Whether reach through a non-forwarding hop keeps the existing evidence
/// instead of the not-forwarded abstention (#6614, #7549).
///
/// The abstention exists because an oracle on a caller's result cannot be
/// paired with the owner's result: it might or might not discriminate the
/// owner's change. When every oracle the caller-calling tests hold is weak
/// on its own terms, that question does not arise: the oracle cannot
/// discriminate the caller's result exactly, so it cannot discriminate the
/// owner's either, and the weak oracle's gap is established without
/// pairing. Value families take this for any hop; side-effect and
/// call-deletion families keep their target-passing rule unless every
/// observed hop is a local-macro argument hop, which never passes a target
/// either way.
pub(crate) fn hop_reach_keeps_weak_oracle_gap(
    owner: &FunctionSummary,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
    effect_family: bool,
) -> bool {
    let hops = observed_hops(chain, related_tests);
    if !caller_oracles_are_all_weak(owner, hops, related_tests) {
        return false;
    }
    // An effect family takes the exception only when every observed hop is
    // a local-macro argument hop (#7622 review): a plain fn hop keeps the
    // target-passing rule.
    !effect_family || hops.iter().all(|hop| hop.through_macro)
}

/// Whether the related tests that call a caller hold at least one oracle
/// and every one is weak on its own terms, against the owner as well as
/// the caller. Fail closed: any doubt answers `false` and the abstention
/// stands.
///
/// - Every observed hop's caller is production code. A test-local helper
///   (`fn reads_back(v: u32) -> bool { read_u32(&v.to_be_bytes()) == v }`)
///   is part of the oracle, so `assert!(reads_back(v))` is exact however
///   the assertion itself reads.
/// - Every observed hop that is a call carries the callee's value as data
///   ([`caller_carries_callee_as_data`]). A caller that branches on it
///   (`if title() == "ripr" { Ok(()) } else { Err(()) }`) turns the
///   owner's exact value into exactly the shape a loose check reads, so
///   `assert!(parse().is_ok())` would pin the owner.
/// - Every assertion is a plain `assert!` whose condition, under any `!`
///   or parentheses, is an ordering or `!=` comparison without a `bool`
///   literal or a cast (`assert!(doubled_rate() > 0)`) or one of the broad
///   projections `is_empty`, `is_some`, `is_none`, `is_ok`, `is_err`.
///   Exact, snapshot, mock or unknown oracles, a bare caller call
///   (`assert!(caller(..))`, an exact pin of its `bool`), and projections
///   such as `assert_eq!(banner().len(), 6)` might pin the owner through
///   the caller.
/// - No such test unwraps or propagates with `?`, `unwrap` or `expect`,
///   which are implicit oracles on the caller's shape.
fn caller_oracles_are_all_weak(
    owner: &FunctionSummary,
    hops: &[HelperHop],
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
) -> bool {
    use crate::analysis::facts::FunctionSourceRole;
    use crate::domain::{OracleKind, RelationReason};
    if hops.is_empty()
        || hops.iter().enumerate().any(|(step, hop)| {
            let callee = match step.checked_sub(1) {
                None => Some(owner),
                Some(below) => hops.get(below).map(|lower| &lower.caller),
            };
            hop.caller.source_role != FunctionSourceRole::Production
                || hop.receiver.is_some()
                || (!hop.through_macro
                    && !callee.is_some_and(|callee| {
                        returns_std_scalar_or_string(&callee.body)
                            && caller_carries_callee_as_data(&hop.caller.body, &callee.name)
                    }))
        })
    {
        return false;
    }
    let caller_tests = || {
        related_tests
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
    };
    if caller_tests().any(|(test, _)| {
        let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
        masked.contains('?') || contains_word(&masked, "unwrap") || contains_word(&masked, "expect")
    }) {
        return false;
    }
    let mut assertions = caller_tests()
        .flat_map(|(test, _)| test.assertions.iter())
        .peekable();
    assertions.peek().is_some()
        && assertions.all(|assertion| {
            matches!(
                assertion.kind,
                OracleKind::RelationalCheck | OracleKind::BroadError | OracleKind::SmokeOnly
            ) && crate::analysis::extract::outer_assertion_condition(&assertion.text)
                .is_some_and(|condition| condition_is_weak(&condition))
        })
}

/// See [`caller_oracles_are_all_weak`]: the condition of a plain `assert!`.
fn condition_is_weak(condition: &str) -> bool {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast::{self, BinaryOp, CmpOp, HasArgList};
    let source = format!("fn __condition() {{ {} }}", condition.trim());
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&source) else {
        return false;
    };
    let tail = parse
        .tree()
        .syntax()
        .children()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list())
        .filter(|list| list.statements().next().is_none())
        .and_then(|list| list.tail_expr());
    let mut expr = tail;
    while let Some(current) = expr.clone() {
        expr = match current {
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
                prefix.expr()
            }
            _ => break,
        };
    }
    match expr {
        Some(ast::Expr::BinExpr(bin)) => {
            matches!(
                bin.op_kind(),
                Some(BinaryOp::CmpOp(
                    CmpOp::Ord { .. } | CmpOp::Eq { negated: true }
                ))
            ) && [bin.lhs(), bin.rhs()]
                .into_iter()
                .all(|side| side.is_some_and(|side| plain_operand(&side)))
        }
        Some(ast::Expr::MethodCallExpr(call)) => {
            call.arg_list()
                .is_some_and(|args| args.args().next().is_none())
                && call
                    .receiver()
                    .is_some_and(|receiver| plain_call(&receiver))
                && call.name_ref().is_some_and(|name| {
                    matches!(
                        name.text(),
                        "is_empty" | "is_some" | "is_none" | "is_ok" | "is_err"
                    )
                })
        }
        _ => false,
    }
}

/// An operand of a weak comparison (#7549 Devin review): a non-`bool`
/// literal, a plain call [`plain_call`], or `<plain call>.len()`. Anything
/// else, such as `banner().strip_prefix("ripr!").map(..)`, a cast or a
/// local binding, may already hold an exact decision on the caller's value.
fn plain_operand(expr: &ra_ap_syntax::ast::Expr) -> bool {
    use ra_ap_syntax::ast::{self, HasArgList};
    match expr {
        ast::Expr::Literal(literal) => !matches!(literal.kind(), ast::LiteralKind::Bool(_)),
        ast::Expr::ParenExpr(paren) => paren.expr().is_some_and(|inner| plain_operand(&inner)),
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| name.text() == "len")
                && call
                    .arg_list()
                    .is_some_and(|args| args.args().next().is_none())
                && call
                    .receiver()
                    .is_some_and(|receiver| plain_call(&receiver))
        }
        _ => plain_call(expr),
    }
}

/// A call through a path (`banner()`, `titled("!")`, `a::b(c)`) whose
/// arguments are non-`bool` literals, paths or references to them: the
/// value the caller returns, with nothing applied to it.
fn plain_call(expr: &ra_ap_syntax::ast::Expr) -> bool {
    use ra_ap_syntax::ast::{self, HasArgList};
    fn plain_argument(argument: &ast::Expr) -> bool {
        match argument {
            ast::Expr::Literal(literal) => !matches!(literal.kind(), ast::LiteralKind::Bool(_)),
            ast::Expr::PathExpr(_) => true,
            ast::Expr::RefExpr(reference) => {
                reference.expr().is_some_and(|inner| plain_argument(&inner))
            }
            _ => false,
        }
    }
    match expr {
        ast::Expr::ParenExpr(paren) => paren.expr().is_some_and(|inner| plain_call(&inner)),
        ast::Expr::CallExpr(call) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(_)))
                && call
                    .arg_list()
                    .is_some_and(|args| args.args().all(|argument| plain_argument(&argument)))
        }
        _ => false,
    }
}

/// Whether `body`'s declared return type is a std string or scalar
/// (`&str`, `&'static str`, `String`, `char`, an integer or a float), so
/// `format!`, `to_string`, `clone` and `+ "lit"` on the value run std code
/// that carries data (#7549 review B3). A user type may carry a `Display`,
/// `Clone`, `From` or `Add` impl that decides on the value, so it fails
/// closed.
fn returns_std_scalar_or_string(body: &str) -> bool {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast;
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    let Some(ty) = parse
        .tree()
        .syntax()
        .children()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.ret_type())
        .and_then(|ret| ret.ty())
    else {
        return false;
    };
    let text: String = ty
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    matches!(
        text.as_str(),
        "&str"
            | "&'staticstr"
            | "String"
            | "char"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
    )
}

/// Whether a hop caller hands its callee's value on as data, never as a
/// decision (#7549 review). Allowlist, fail closed: the caller parses
/// cleanly and does not return `bool`; its body calls only the callee, the
/// wrappers `Some`/`Ok`/`Err`/`String::from`/`Box::new` and the
/// argument-free methods `to_string`/`to_owned`/`clone`; its only
/// operator is `+` with a string literal operand; its only macros are
/// `format!` and `concat!`, whose tokens name only the callee, the caller's
/// parameters and those methods; its body is one tail expression naming
/// the callee, so the call is never evaluated and discarded; and it holds
/// no branch, loop, early exit,
/// `?`, cast, closure, index or other operator. `format!("[{}]", title())`
/// and `title().to_string() + "!"` carry data. A decision on the value,
/// in the caller (`if title() == "ripr" {..}`) or in anything it calls
/// (`check(title())`, `port_str().parse()`, `TABLE.get(key())`,
/// `100 / d()`), can make a loose check pin the owner, so it does not.
fn caller_carries_callee_as_data(body: &str, callee: &str) -> bool {
    use ra_ap_syntax::ast::{self, ArithOp, BinaryOp, HasArgList, HasName};
    use ra_ap_syntax::{AstNode, SyntaxKind};
    const METHODS: [&str; 3] = ["to_string", "to_owned", "clone"];
    const WRAPPERS: [&str; 5] = ["Some", "Ok", "Err", "String::from", "Box::new"];
    if callee.is_empty() {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().children().find_map(ast::Fn::cast) else {
        return false;
    };
    if function
        .ret_type()
        .and_then(|ret| ret.ty())
        .is_some_and(|ty| ty.syntax().text() == "bool")
    {
        return false;
    }
    let parameters: Vec<String> = function
        .param_list()
        .into_iter()
        .flat_map(|list| list.params())
        .filter_map(|param| match param.pat()? {
            ast::Pat::IdentPat(ident) => ident.name().map(|name| name.text().to_string()),
            _ => None,
        })
        .collect();
    let Some(block) = function.body() else {
        return false;
    };
    // #7549 Devin review: the callee's value must reach the return. A body
    // of one tail expression that names the callee leaves no statement in
    // which the call could be evaluated and discarded.
    let Some(statements) = block.stmt_list() else {
        return false;
    };
    let tail_names_callee = statements.tail_expr().is_some_and(|tail| {
        tail.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == callee)
    });
    if statements.statements().next().is_some() || !tail_names_callee {
        return false;
    }
    let string_literal = |expr: Option<ast::Expr>| {
        matches!(
            expr,
            Some(ast::Expr::Literal(literal))
                if matches!(literal.kind(), ast::LiteralKind::String(_))
        )
    };
    block.syntax().descendants().all(|node| match node.kind() {
        SyntaxKind::STMT_LIST
        | SyntaxKind::BLOCK_EXPR
        | SyntaxKind::EXPR_STMT
        | SyntaxKind::LET_STMT
        | SyntaxKind::IDENT_PAT
        | SyntaxKind::NAME
        | SyntaxKind::NAME_REF
        | SyntaxKind::PATH
        | SyntaxKind::PATH_SEGMENT
        | SyntaxKind::PATH_EXPR
        | SyntaxKind::LITERAL
        | SyntaxKind::ARG_LIST
        | SyntaxKind::PAREN_EXPR
        | SyntaxKind::REF_EXPR
        | SyntaxKind::TUPLE_EXPR
        | SyntaxKind::MACRO_EXPR
        | SyntaxKind::TOKEN_TREE => true,
        SyntaxKind::CALL_EXPR => ast::CallExpr::cast(node).is_some_and(|call| {
            matches!(call.expr(), Some(ast::Expr::PathExpr(path))
            if path.path().is_some_and(|path| {
                let text = path.syntax().text().to_string();
                text == callee || WRAPPERS.contains(&text.as_str())
            }))
        }),
        SyntaxKind::METHOD_CALL_EXPR => ast::MethodCallExpr::cast(node).is_some_and(|call| {
            call.arg_list()
                .is_some_and(|args| args.args().next().is_none())
                && call
                    .name_ref()
                    .is_some_and(|name| METHODS.contains(&name.text()))
        }),
        SyntaxKind::BIN_EXPR => ast::BinExpr::cast(node).is_some_and(|bin| {
            bin.op_kind() == Some(BinaryOp::ArithOp(ArithOp::Add))
                && (string_literal(bin.lhs()) || string_literal(bin.rhs()))
        }),
        SyntaxKind::MACRO_CALL => ast::MacroCall::cast(node).is_some_and(|call| {
            let named = call
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| matches!(name.text(), "format" | "concat"));
            named
                && call.token_tree().is_some_and(|tree| {
                    tree.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .all(|token| match token.kind() {
                            SyntaxKind::IDENT => {
                                let text = token.text();
                                text == callee
                                    || parameters.iter().any(|parameter| parameter == text)
                                    || METHODS.contains(&text)
                            }
                            SyntaxKind::STRING
                            | SyntaxKind::INT_NUMBER
                            | SyntaxKind::COMMA
                            | SyntaxKind::DOT
                            | SyntaxKind::AMP
                            | SyntaxKind::L_PAREN
                            | SyntaxKind::R_PAREN
                            | SyntaxKind::WHITESPACE => true,
                            _ => false,
                        })
                })
        }),
        _ => false,
    })
}

/// [`chain_forwards_owner_result`] over only the hops the related tests
/// observe (#6780 review): a test calling an intermediate hop caller
/// (`middle(10)`) observes that caller's result, so hops above the highest
/// hop any `helper_owner_call` test calls directly do not matter. The
/// highest such hop across all those tests bounds the check; a test whose
/// called hop cannot be determined checks the whole chain (fail closed).
pub(crate) fn chain_forwards_to_observed_hops(
    owner_name: &str,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
    index: &RustIndex,
) -> bool {
    let hops = observed_hops(chain, related_tests);
    hops_forward_owner_result(owner_name, hops)
        || asserting_method_entry(owner_name, hops, index).is_some()
}

/// The function the hop at `step` calls: the owner for the first hop, the
/// previous hop's caller above it.
fn hop_callee<'a>(chain: &'a HelperChain, owner_name: &'a str, step: usize) -> Option<&'a str> {
    match step.checked_sub(1) {
        None => Some(owner_name),
        Some(below) => chain
            .hops
            .get(below)
            .map(|lower| lower.caller.name.as_str()),
    }
}

/// Whether every observed hop of `chain` is a plain free call whose bare name
/// can only mean the chain's function (#9638): the callee is the one
/// workspace function of its name, declared in the caller's own file and
/// module scope outside any `impl`, is not imported, macro-defined, rebound
/// by any pattern (parameters included), `const`, `static` or `use` in the
/// caller, and no hop is a method call or a macro argument.
fn free_call_chain_is_identity_bound(
    owner_name: &str,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
    index: &RustIndex,
) -> bool {
    let observed = observed_hops(chain, related_tests);
    !observed.is_empty()
        && observed.iter().enumerate().all(|(step, hop)| {
            // A method or macro-argument hop never forwards (the forwarding
            // check refuses it), so only the call form is read here.
            hop_callee(chain, owner_name, step).is_some_and(|callee| {
                is_direct_call_site(&hop.call_text, callee)
                    && caller_names_callee_only_as_a_call(&hop.caller.body, callee)
                    && callee_declared_beside_caller(callee, &hop.caller, index)
            })
        })
        && hops_call_the_indexed_callees(owner_name, observed, index)
}

/// Callee and caller sit in the same enclosing scopes, none of them an `impl`
/// (a bare call never names an associated fn) or a function body or other
/// opaque block (which may hold a shadowing `use` or item).
fn scopes_allow_a_bare_call(callee: &[BlockScope], caller: &[BlockScope]) -> bool {
    callee == caller
        && !callee
            .iter()
            .any(|scope| matches!(scope, BlockScope::Impl(_) | BlockScope::Opaque(_)))
}

/// Whether every whole-word occurrence of `callee` in the caller's masked
/// text (signature included) is a direct call `callee(` that no `fn` or
/// raw-identifier prefix turns into a declaration, and the text holds no `use`
/// item or macro definition. A
/// pattern (`(inner, _)`, `&inner`, `Some(inner)`, `S { inner }`), a closure
/// parameter, a `const`/`static` of the name and a block-level glob import all
/// leave an occurrence that is not a call, or a `use`, and answer `false`.
fn caller_names_callee_only_as_a_call(caller_text: &str, callee: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(caller_text);
    if masked.len() != caller_text.len() || callee.is_empty() {
        return false;
    }
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    if contains_word(&masked, "use") || contains_word(&masked, "macro_rules") {
        return false;
    }
    masked.match_indices(callee).all(|(at, _)| {
        let before = &masked[..at];
        let after = &masked[at + callee.len()..];
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            return true;
        }
        let previous_word = before
            .trim_end()
            .rsplit(|ch: char| !is_word(ch))
            .next()
            .unwrap_or("");
        // `fn inner(..)` and `struct inner(..)` declare the name with a `(`
        // after it; every other binding form (`let`, `const`, `static`,
        // patterns, parameters) leaves an occurrence that no `(` follows.
        after.trim_start().starts_with('(')
            && ![
                "fn", "struct", "enum", "union", "type", "trait", "mod", "macro",
            ]
            .contains(&previous_word)
            && !before.trim_end().ends_with(['#', '.', '|', '&', ':'])
    })
}

/// Whether the one workspace function `callee_name` is declared in the same
/// file and the same module scope as `caller`, neither inside an `impl`, so a
/// bare call of its name from `caller` can only mean that item (a `use`, glob
/// import or other module's function of the name cannot take its place).
fn callee_declared_beside_caller(
    callee_name: &str,
    caller: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some(callee) = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name)
    else {
        return false;
    };
    // A callee in another file has no `fn <name>` on that line of the caller's
    // file (two such functions would make the name non-unique), so its scopes
    // read `None` below and the answer is `false`.
    let Some(file) = index.files().get(&caller.file) else {
        return false;
    };
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&file.source);
    let scopes = |function: &FunctionSummary| {
        scopes_enclosing_fn(&masked, function.start_line, &function.name)
    };
    match (scopes(callee), scopes(caller)) {
        (Some(callee_scopes), Some(caller_scopes)) => {
            scopes_allow_a_bare_call(&callee_scopes, &caller_scopes)
        }
        _ => false,
    }
}

/// [`chain_forwards_to_observed_hops`] for a return-value owner, where a hop
/// may also hand the call's result on shifted by a decimal integer literal
/// (`inner(x) + 1`, `1 + inner(x)`, `inner(x) - 1`) when the owner and every
/// observed hop caller declare a builtin integer return type (#9638). Adding
/// or subtracting a constant is injective on an integer type, wrapping or
/// panicking on overflow, so an exact value at the entry still moves with the
/// owner's. A custom type (`impl Add<i32>`), a float, a string, any other
/// operator and any other operand keep the strict reading.
pub(crate) fn chain_forwards_return_to_observed_hops(
    owner_name: &str,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
    index: &RustIndex,
    identity: &std::cell::OnceCell<bool>,
) -> bool {
    if chain_forwards_to_observed_hops(owner_name, chain, related_tests, index) {
        return true;
    }
    let hops = observed_hops(chain, related_tests);
    let identity_bound = || {
        *identity.get_or_init(|| {
            free_call_chain_is_identity_bound(owner_name, chain, related_tests, index)
        })
    };
    (hops_forward_owner_result_with(owner_name, hops, true)
        && owner_and_hops_return_builtin_integers(owner_name, hops, index)
        && identity_bound())
        || (hops_carry_owner_string_data(owner_name, hops, index) && identity_bound())
}

/// Every observed hop hands its callee's std string or scalar value on as
/// injective data (#11248): the caller is one tail expression that carries the
/// callee through `format!` with only plain `{}` placeholders,
/// `to_string`/`to_owned`/`clone`, `+ "lit"` or a `Some`/`Ok`/`String::from`
/// wrapper ([`caller_carries_callee_as_data`]), so an exact value at the entry
/// moves with the owner's. A width, precision or `{:?}` spec can truncate or
/// re-render the value, and a user type's `Display`/`From` can decide on it, so
/// both fail closed. The owner and every hop caller declare a std data return
/// type no workspace type or import shadows.
fn hops_carry_owner_string_data(owner_name: &str, hops: &[HelperHop], index: &RustIndex) -> bool {
    let std_data_return = |function: &FunctionSummary| {
        super::owner_pin::declared_return_type(&function.body).is_some_and(|returned| {
            let returned = returned.trim();
            returns_std_scalar_or_string(&function.body)
                && super::owner_pin::workspace_type_name_count(returned, index) == 0
                && !index.files().get(&function.file).is_some_and(|file| {
                    let masked =
                        crate::analysis::language::mask_rust_comments_and_strings(&file.source);
                    let scopes = scopes_enclosing_fn(&masked, function.start_line, &function.name);
                    file_use_binds_name(&file.source, returned, scopes.as_deref())
                })
        })
    };
    let owners: Vec<&FunctionSummary> = index
        .functions()
        .iter()
        .filter(|function| function.name == owner_name)
        .collect();
    let [owner] = owners.as_slice() else {
        return false;
    };
    // A value the owner builds with a macro (`concat!("ri", "pr")`) is not
    // expanded here, so what the exact value at the entry pins stays unknown.
    let owner_builds_with_macro = || {
        crate::analysis::syntax::parse_clean_source_file(&owner.body).is_none_or(|parse| {
            use ra_ap_syntax::{AstNode, SyntaxKind};
            parse
                .tree()
                .syntax()
                .descendants()
                .any(|node| node.kind() == SyntaxKind::MACRO_CALL)
        })
    };
    !hops.is_empty()
        && std_data_return(owner)
        && (!owner_builds_with_macro()
            || super::propagation_witness::concat_literal_tail(owner, index).is_some())
        && hops.iter().enumerate().all(|(step, hop)| {
            let callee = match step.checked_sub(1) {
                None => *owner,
                Some(below) => match hops.get(below) {
                    Some(lower) => &lower.caller,
                    None => return false,
                },
            };
            !hop.reach_only()
                && !hop.module_qualified
                && hop.receiver.is_none()
                && !hop.transparent_macros_rebound
                && hop.caller.source_role == crate::analysis::facts::FunctionSourceRole::Production
                && std_data_return(&hop.caller)
                && caller_carries_callee_as_data(&hop.caller.body, &callee.name)
                && format_placeholders_are_plain(&hop.caller.body)
                && carried_value_stays_injective(&hop.caller.body, &callee.name)
                && !caller_rebinds_parameter(&hop.caller.body, &callee.name)
                && !hop_invokes_opaque_macro(hop, &callee.name)
        })
}

/// The callee's value reaches the caller's result through nothing that can
/// collapse it (#11248): the callee is named once (so it is never nested in
/// its own arguments), a macro argument's `&` is a unary borrow, never a
/// bitwise and, and a `.name` is one of the value-preserving methods, not
/// a caller parameter that happens to share a method's name.
fn carried_value_stays_injective(body: &str, callee: &str) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind};
    const METHODS: [&str; 3] = ["to_string", "to_owned", "clone"];
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    let tokens: Vec<_> = parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() != SyntaxKind::WHITESPACE)
        .collect();
    // The signature names the function, not a call of the callee.
    let body_start = tokens
        .iter()
        .position(|token| token.kind() == SyntaxKind::L_CURLY)
        .unwrap_or(0);
    let body_tokens = &tokens[body_start..];
    let callee_mentions = body_tokens
        .iter()
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == callee)
        .count();
    callee_mentions == 1
        && body_tokens.iter().enumerate().all(|(at, token)| {
            let previous = at.checked_sub(1).map(|before| body_tokens[before].kind());
            match token.kind() {
                SyntaxKind::AMP => matches!(
                    previous,
                    None | Some(SyntaxKind::L_PAREN | SyntaxKind::COMMA | SyntaxKind::L_CURLY)
                ),
                SyntaxKind::IDENT if previous == Some(SyntaxKind::DOT) => {
                    METHODS.contains(&token.text())
                }
                _ => true,
            }
        })
}

/// Every string literal in `body` uses only the plain `{}` placeholder (and
/// `{{`/`}}` escapes): no width, precision, fill, radix or `{:?}` spec that
/// could drop or re-render part of an interpolated value.
fn format_placeholders_are_plain(body: &str) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(body) else {
        return false;
    };
    parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::STRING)
        .all(|token| {
            let text = token.text().replace("{{", "").replace("}}", "");
            text.replace("{}", "")
                .chars()
                .all(|ch| ch != '{' && ch != '}')
        })
}

/// The owner and every hop caller declare a builtin integer return type that
/// no workspace type of that name shadows.
fn owner_and_hops_return_builtin_integers(
    owner_name: &str,
    hops: &[HelperHop],
    index: &RustIndex,
) -> bool {
    const INTEGERS: &[&str] = &[
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ];
    let integer_return = |function: &FunctionSummary| {
        super::owner_pin::declared_return_type(&function.body).is_some_and(|returned| {
            let returned = returned.trim();
            INTEGERS.contains(&returned)
                && super::owner_pin::workspace_type_name_count(returned, index) == 0
                && !index.files().get(&function.file).is_some_and(|file| {
                    let masked =
                        crate::analysis::language::mask_rust_comments_and_strings(&file.source);
                    let scopes = scopes_enclosing_fn(&masked, function.start_line, &function.name);
                    file_use_binds_name(&file.source, returned, scopes.as_deref())
                })
        })
    };
    // Uniqueness of each name is the identity check's, which callers AND in.
    index
        .functions()
        .iter()
        .find(|function| function.name == owner_name)
        .is_some_and(integer_return)
        && hops.iter().all(|hop| integer_return(&hop.caller))
}

/// Whether some `use` item of `source` binds `name`, by path or rename
/// (`use ext::Wide as i64;`, `use ext::i64;`), or is a glob import that could
/// bring such a name in (`use ext::*;`). A `super::*` / `self::*` glob stands
/// for the parent module's imports, which this file cannot show, so it is
/// exempt only where it sits in a scope that does not enclose the function
/// (an inline `mod tests { use super::*; }` beside it); a glob at file top
/// level or in the function's own module, or one whose scope cannot be read
/// (`function_scopes` is `None`), answers `true`.
fn file_use_binds_name(source: &str, name: &str, function_scopes: Option<&[BlockScope]>) -> bool {
    let is_parent_glob = |path: &str| matches!(path, "super::*" | "self::*");
    let imports = super::reveal::flattened_use_paths(source);
    let binds = imports.iter().any(|import| {
        if import.path.ends_with('*') {
            return !is_parent_glob(import.path.as_str());
        }
        import
            .alias
            .as_deref()
            .unwrap_or_else(|| import.path.rsplit("::").next().unwrap_or(""))
            == name
    });
    if binds {
        return true;
    }
    if !imports.iter().any(|import| is_parent_glob(&import.path)) {
        return false;
    }
    let Some(function_scopes) = function_scopes else {
        return true;
    };
    let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    masked.match_indices("use").any(|(at, _)| {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + 3..].chars().next().is_some_and(is_word)
        {
            return false;
        }
        let end = masked[at..]
            .find(';')
            .map_or(masked.len(), |found| at + found + 1);
        let statement = &masked[at..end];
        if !super::reveal::flattened_use_paths(statement)
            .iter()
            .any(|import| is_parent_glob(&import.path))
        {
            return false;
        }
        scopes_before(&masked, at)
            .is_none_or(|glob_scopes| function_scopes.starts_with(&glob_scopes))
    })
}

/// `text` (masked) is one exact direct call of `callee` with a decimal
/// integer literal added or subtracted: `call + 1`, `1 + call`, `call - 1`.
fn is_integer_offset_of_call(text: &str, callee: &str) -> bool {
    let is_literal = |operand: &str| {
        let operand = operand.trim();
        !operand.is_empty()
            && operand.starts_with(|ch: char| ch.is_ascii_digit())
            && operand.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
    };
    let text = text.trim();
    if direct_call_paren(text, callee) == Some(0) {
        let Some(close) = matching_close(text, callee.len()) else {
            return false;
        };
        let rest = text[close + 1..].trim_start();
        return ["+", "-"].iter().any(|op| {
            rest.strip_prefix(op)
                .is_some_and(|operand| !operand.starts_with(['=', '>']) && is_literal(operand))
        });
    }
    text.split_once('+')
        .is_some_and(|(literal, call)| is_literal(literal) && is_exact_call(call.trim(), callee))
}

/// The returned-ledger proof covers only the first caller. It may replace that
/// hop's ordinary dropped-result explanation only when no higher hop is observed.
/// Keep higher forwarding failures visible until their identity is established.
pub(crate) fn returned_ledger_caller_is_observed(
    ledger: &ReturnedLedger,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
) -> bool {
    let hops = observed_hops(chain, related_tests);
    hops.len() == 1
        && hops[0].caller.id == ledger.caller
        && related_tests
            .iter()
            .any(|(_, reason)| *reason == crate::domain::RelationReason::HelperOwnerCall)
        && related_tests.iter().all(|(test, reason)| {
            *reason != crate::domain::RelationReason::HelperOwnerCall
                || test.calls.iter().any(|call| {
                    call.name == hops[0].caller.name
                        && is_direct_call_site(&call.text, &hops[0].caller.name)
                })
        })
}

/// The hops a related test observes: up to the highest hop any
/// `helper_owner_call` test calls directly, or the whole chain when a
/// test's called hop cannot be determined or none is found (fail closed).
fn observed_hops<'a>(
    chain: &'a HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
) -> &'a [HelperHop] {
    let mut highest: Option<usize> = None;
    for (test, reason) in related_tests {
        if *reason != crate::domain::RelationReason::HelperOwnerCall {
            continue;
        }
        let called = chain.hops.iter().rposition(|hop| {
            test.calls.iter().any(|call| {
                call.name == hop.caller.name && is_direct_call_site(&call.text, &hop.caller.name)
            })
        });
        let Some(called) = called else {
            return &chain.hops;
        };
        highest = Some(highest.map_or(called, |top| top.max(called)));
    }
    highest
        .and_then(|top| chain.hops.get(..=top))
        .unwrap_or(&chain.hops)
}

/// For a side-effect or call-deletion probe reached only through the chain
/// (#6780 round 5): whether the state the owner's change acts on reaches a
/// related test's call. The probe expression must name at least one owner
/// parameter (the effect target, `out` in `out.push(10)`), and every
/// observed hop must pass each such parameter through from its own
/// parameter, unchanged and not rebound (`wrapper(out) { record(out) }`).
/// A fresh temporary (`record(&mut Vec::new())`), a wrapper-local
/// (`let mut v = ..; record(&mut v)`), a field, a static or any other
/// argument answers `false`: the caller's test cannot see that state, so
/// propagation abstains (fail closed).
pub(crate) fn chain_passes_effect_target_to_observed_hops(
    owner: &FunctionSummary,
    probe_expression: &str,
    chain: &HelperChain,
    related_tests: &[(
        &crate::analysis::facts::TestSummary,
        crate::domain::RelationReason,
    )],
) -> bool {
    use super::activation::function_parameters;
    let hops = observed_hops(chain, related_tests);
    let owner_parameters = function_parameters(owner);
    let mut tracked: Vec<usize> = owner_parameters
        .iter()
        .enumerate()
        .filter(|(_, parameter)| {
            is_identifier(parameter) && parameter.as_str() != "self" && {
                let masked =
                    crate::analysis::language::mask_rust_comments_and_strings(probe_expression);
                contains_word(&masked, parameter)
            }
        })
        .map(|(index, _)| index)
        .collect();
    // #6614: a macro-argument hop passes no state the analyzer can follow.
    // #8999: qualified-hop identity establishes reach, not effect propagation.
    // #9329: a method hop hands its callee the receiver's state as well as
    // its arguments; the effect target is not followed through it.
    if tracked.is_empty()
        || hops.is_empty()
        || hops
            .iter()
            .any(|hop| hop.reach_only() || hop.module_qualified || hop.receiver.is_some())
    {
        return false;
    }
    for hop in hops {
        let caller_parameters = function_parameters(&hop.caller);
        let mut next = Vec::new();
        for index in &tracked {
            let Some(argument) = hop.arguments.get(*index).map(|argument| argument.trim()) else {
                return false;
            };
            let Some(position) = caller_parameters
                .iter()
                .position(|parameter| parameter == argument)
            else {
                return false;
            };
            if !is_identifier(argument) || caller_rebinds_parameter(&hop.caller.body, argument) {
                return false;
            }
            next.push(position);
        }
        tracked = next;
    }
    true
}

/// #9329: the asserting entry of a method-hop chain. The top hop is a
/// `#[cfg(test)]` check helper that makes the method hop's receiver call
/// (`fn check(expected, b: ByteSize, si) { assert_eq!(expected, b.to_string_as(si)) }`)
/// and does nothing else, so the helper's assertion observes the result of
/// that call directly. It answers the top hop when:
///
/// - every hop below it hands the owner's result straight to its caller's
///   return ([`hops_forward_owner_result`]), so the method's result is the
///   owner's result with no transformation;
/// - the helper's body is exactly one `assert_eq!`/`assert_ne!` statement,
///   so nothing rebinds, drops or reshapes the call's result first;
/// - one compared operand is exactly the hop's call, `<receiver>.<method>(<args>)`
///   with the hop's own arguments, and the other operand names neither the
///   receiver, the method, nor a direct call of the owner (an expected
///   value derived from the same call would make the comparison trivial).
///
/// Anything else, including a chain of one hop, answers `None` (fail closed).
pub(crate) fn asserting_method_entry<'a>(
    owner_name: &str,
    hops: &'a [HelperHop],
    index: &RustIndex,
) -> Option<&'a HelperHop> {
    use crate::analysis::facts::FunctionSourceRole;
    let (top, below) = hops.split_last()?;
    let method = below.last()?.caller.name.as_str();
    let receiver = top.receiver.as_ref()?.parameter()?;
    if top.reach_only()
        || top.caller.source_role != FunctionSourceRole::CfgTestModule
        || !hops_forward_owner_result(owner_name, below)
        || !hops_call_the_indexed_callees(owner_name, below, index)
        || !top
            .arguments
            .iter()
            .all(|argument| is_identifier(argument.trim()))
    {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&top.caller.body);
    if masked.len() != top.caller.body.len() {
        return None;
    }
    let open = masked.find('{')?;
    let close = masked.rfind('}')?;
    let inner = top.caller.body.get(open + 1..close)?.trim();
    let masked_inner = masked.get(open + 1..close)?.trim();
    // Exactly one statement: the assertion macro, with at most a closing `;`.
    let statement = masked_inner.strip_suffix(';').unwrap_or(masked_inner);
    if !(statement.starts_with("assert_eq!(") || statement.starts_with("assert_ne!("))
        || statement.contains(';')
        || super::reveal::matching_parenthesis(statement, "assert_eq!".len())
            .is_none_or(|end| end + 1 != statement.len())
    {
        return None;
    }
    let raw_statement = inner.strip_suffix(';').unwrap_or(inner);
    let operands = super::reveal::assertion_comparison_operands(raw_statement)?;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let call = squash(&format!(
        "{receiver}.{method}({})",
        top.arguments
            .iter()
            .map(|argument| argument.trim())
            .collect::<Vec<_>>()
            .join(",")
    ));
    let other = if squash(operands[0]).trim_start_matches('&') == call {
        operands[1]
    } else if squash(operands[1]).trim_start_matches('&') == call {
        operands[0]
    } else {
        return None;
    };
    let other_masked = crate::analysis::language::mask_rust_comments_and_strings(other);
    let names_word = |text: &str, word: &str| contains_word(text, word);
    if names_word(&other_masked, receiver)
        || names_word(&other_masked, method)
        || is_direct_call_site(&other_masked, owner_name)
    {
        return None;
    }
    Some(top)
}

/// #9329: every hop below the asserting entry calls the workspace function the
/// chain names, not another item that only shares its bare name. A hop's caller
/// file that imports (or macro-defines) the callee name, or a caller body that
/// rebinds it, makes the call unresolved, so the observed result may belong to
/// `std::cmp::min` rather than the changed `min`. The callee must also be the
/// one workspace function of that name. Anything unresolved refuses the hop.
fn hops_call_the_indexed_callees(owner_name: &str, hops: &[HelperHop], index: &RustIndex) -> bool {
    let files = index.files();
    hops.iter().enumerate().all(|(step, hop)| {
        let callee = match step.checked_sub(1) {
            None => owner_name,
            Some(below) => match hops.get(below) {
                Some(lower) => lower.caller.name.as_str(),
                None => return false,
            },
        };
        let Some(file) = files.get(&hop.caller.file) else {
            return false;
        };
        callee_is_unique(callee, index)
            && !caller_body_rebinds_free_callee_name(&hop.caller.body, callee)
            && !super::reveal::file_imports_foreign_callee_name(
                &file.source,
                callee,
                &index.package_names,
            )
    })
}

/// Whether `body` rebinds the bare name `callee` before a tail call: a nested
/// `fn`/`const`/`static`, a `let` binding, or a `use` item that imports that
/// name into the caller's scope (#10357 item 2). Unrelated `use` items do not
/// count; the full [`caller_names_callee_only_as_a_call`] scan is reserved for
/// identity-bound chains (#9638).
fn caller_body_rebinds_free_callee_name(body: &str, callee: &str) -> bool {
    if callee.is_empty() {
        return true;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    if ["fn ", "let ", "let mut ", "static ", "const "]
        .iter()
        .any(|prefix| {
            let pattern = format!("{prefix}{callee}");
            masked.match_indices(&pattern).any(|(at, _)| {
                !masked[..at].chars().next_back().is_some_and(is_word)
                    && !masked[at + pattern.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
        })
    {
        return true;
    }
    super::reveal::flattened_use_paths(body)
        .iter()
        .any(|import| {
            import.alias.as_deref() == Some(callee)
                || import.path.rsplit("::").next() == Some(callee)
        })
}

fn hops_forward_owner_result(owner_name: &str, hops: &[HelperHop]) -> bool {
    hops_forward_owner_result_with(owner_name, hops, false)
}

fn hops_forward_owner_result_with(
    owner_name: &str,
    hops: &[HelperHop],
    integer_offset: bool,
) -> bool {
    !hops.is_empty()
        && hops.iter().enumerate().all(|(step, hop)| {
            // #6614: a macro-argument hop is not expanded; whether the
            // macro hands the callee's result on is unknown.
            // #8999: a module-qualified hop has no result-forwarding proof.
            // #9329: a method hop never forwards: its caller makes a
            // receiver call whose result no tail-forwarding rule reads.
            if hop.reach_only()
                || (hop.module_qualified && hop.crate_qualifier.is_none())
                || hop.receiver.is_some()
            {
                return false;
            }
            let callee = match step.checked_sub(1) {
                None => owner_name,
                Some(below) => match hops.get(below) {
                    Some(lower) => lower.caller.name.as_str(),
                    None => return false,
                },
            };
            caller_tail_forwards_call(
                &hop.caller,
                callee,
                &hop.call_text,
                &hop.diverging_handlers,
                integer_offset,
                hop.crate_qualifier.as_deref(),
            )
                // #10284: a caller that binds its callee's name
                // (`let is_bulk = |_| true;`) calls the binding, and a
                // user macro may expand to an early `return` the textual
                // return scan cannot see.
                && !caller_rebinds_parameter(&hop.caller.body, callee)
                // #10357 item 2: nested items or a `use` of the same bare name
                // must not forward through a wrapper (`caller_rebinds_parameter`
                // covers `let`/match only).
                && !caller_body_rebinds_free_callee_name(&hop.caller.body, callee)
                && !hop_invokes_opaque_macro(hop, callee)
                && hop.arguments.iter().all(|argument| {
                    !is_identifier(argument.trim())
                        || !caller_rebinds_parameter(&hop.caller.body, argument.trim())
                })
        })
}

/// Standard macros whose expansion holds no `return` of its own: any
/// `return` in their arguments is caller text the return scan already
/// reads. Panicking ones (`assert!`, `panic!`) end the test, they do not
/// change the forwarded value. Each is a parser-checked
/// [`TRUSTED_MACRO_NAMES`](crate::analysis::syntax::TRUSTED_MACRO_NAMES)
/// entry, so [`transparent_macro_name_rebound`] can establish its identity.
/// The two non-standard names, `json` and `anyhow`, have the same
/// parser-checked binding candidates and a verified drop-in import route.
const TRANSPARENT_STD_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "print",
    "println",
    "eprint",
    "eprintln",
    "dbg",
    "format",
    "format_args",
    "write",
    "writeln",
    "vec",
    "matches",
    "concat",
    "stringify",
    "cfg",
    "column",
    "file",
    "line",
    "module_path",
    // `env!` and `option_env!` expand to a literal read at compile time and
    // evaluate no code. Both are trusted names, so the binding scan sees a
    // local `macro_rules! env` or a foreign import of either (#10357).
    "env",
    "option_env",
    // `include_str!` and `include_bytes!` expand to a literal read from a
    // file at compile time; their argument is a path, never code. Both are
    // trusted names (#14116), so the binding scan sees a rebinding (#10357).
    "include_str",
    "include_bytes",
    // serde_json's `json!` builds a `Value` and has no `return`, `break`,
    // `continue` or `?` of its own (the audit behind
    // `AUDITED_VALUE_MACRO_VERSIONS`). It is not a standard macro: the
    // binding scan exempts only a `use serde_json::json;` whose root the
    // drop-in authority verifies at an audited locked version, and it
    // reports any other import, glob, `#[macro_use]`, local definition or
    // `serde_json` namespace alias as a rebinding (#10357).
    "json",
    // anyhow's `anyhow!` builds an `Error` from a message, format arguments
    // or one error value, each evaluated once, with no `return`, `break`,
    // `continue` or `?` of its own (audited for the same releases). The
    // binding scan treats it like `json!`: only a verified
    // `use anyhow::anyhow;` keeps it, and any other binding of `anyhow`, as a
    // macro or as the crate's namespace, refuses it (#10357).
    "anyhow",
    // #16420: the leveled logging macros of an audited tracing or log
    // release (see `audited_macro_roots`). The binding scan keeps a bare one
    // only behind a verified `use tracing::info;` or `use log::warn;`, and
    // the hop check also requires that its arguments do not mention the
    // callee, since they run only when the level is enabled.
    "trace",
    "debug",
    "info",
    "warn",
    "error",
];

/// The [`TRANSPARENT_STD_MACROS`] names the binding scan reads only for a
/// caller that invokes them bare, so that a rebinding of `env` or
/// `include_str` elsewhere does not withhold credit from a wrapper that
/// never reads it (#10357, #16388).
const BODY_SCOPED_TRANSPARENT_MACROS: &[&str] = &[
    "env",
    "option_env",
    "include_str",
    "include_bytes",
    "json",
    "anyhow",
    "trace",
    "debug",
    "info",
    "warn",
    "error",
];

/// Whether any indexed file binds a [`TRANSPARENT_STD_MACROS`] name to
/// something other than the standard macro, by the parser-backed binding
/// scan the trusted-assertion reading uses. An out-of-line module counts as
/// unresolved, which only withholds forwarding credit. A caller with no
/// `!` invokes no macro, so the index scan is skipped for it. The
/// [`BODY_SCOPED_TRANSPARENT_MACROS`] join the scan only when the caller
/// invokes them bare; any rebinding found still refuses every bare macro.
/// Ordinary-only scans reuse the authority-checked memo, while body-scoped
/// scans run uncached so a rebound body-scoped macro cannot poison the
/// ordinary-wrapper memo.
pub(super) fn transparent_macro_name_rebound(caller_body: &str, index: &RustIndex) -> bool {
    if !caller_body.contains('!') {
        return false;
    }
    let mut uses_body_scoped = false;
    let names: Vec<&str> = TRANSPARENT_STD_MACROS
        .iter()
        .copied()
        .filter(|name| {
            // A body-scoped name joins only for a caller that invokes it
            // bare, by the invocation reading the hop check uses: only a bare
            // invocation reads the scan, and the word in a string or comment
            // (`println!("anyhow error")`) or a qualified path invokes
            // nothing the scan could rebind (#16388, #16420).
            if !BODY_SCOPED_TRANSPARENT_MACROS.contains(name) {
                true
            } else if invokes_bare_macro(caller_body, name) {
                uses_body_scoped = true;
                true
            } else {
                false
            }
        })
        .collect();
    if uses_body_scoped {
        transparent_macro_name_rebound_for_names(index, &names)
    } else {
        index
            .call_identity_memos
            .transparent_macro_rebound(index, || {
                transparent_macro_name_rebound_for_names(index, &names)
            })
    }
}

fn transparent_macro_name_rebound_for_names(index: &RustIndex, names: &[&str]) -> bool {
    let sites = |file: &crate::analysis::facts::FileData,
                 path: &std::path::Path,
                 requested: &[&str],
                 context: &[&str]| {
        crate::analysis::syntax::trusted_macro_binding_sites_in_context(
            &file.source,
            index.macro_scope_crates(),
            requested,
            context,
            &|_, _| false,
            &|krate| index.drop_in_manifests.verified_root(path, krate),
        )
    };
    let may_bind_any = |file: &crate::analysis::facts::FileData, requested: &[&str]| {
        file.macro_candidates
            .as_deref()
            .is_none_or(|candidates| requested.iter().any(|name| candidates.may_bind(name)))
    };
    // #16462: a transparent name the caller does not invoke still reads as
    // its standard macro, so a verified `anyhow!(format!(..))` elsewhere is no
    // `format` binding. That holds only while no indexed file binds the name:
    // a parent module's `macro_rules!` reaches its out-of-line children, which
    // a per-file scan cannot see. Those names, found once and only when the
    // wider context changes a file's answer, stay opaque.
    let extra: Vec<&str> = TRANSPARENT_STD_MACROS
        .iter()
        .copied()
        .filter(|name| !names.contains(name))
        .collect();
    let bound_anywhere = std::cell::OnceCell::new();
    index.files().iter().any(|(path, file)| {
        if !may_bind_any(&file, names) || sites(&file, path, names, names).is_empty() {
            return false;
        }
        let bound: &BTreeSet<String> = bound_anywhere.get_or_init(|| {
            index
                .files()
                .iter()
                .filter(|(_, other)| may_bind_any(other, &extra))
                .flat_map(|(other_path, other)| sites(&other, other_path, &extra, &extra))
                .map(|(name, _)| name)
                .collect()
        });
        let context: Vec<&str> = names
            .iter()
            .copied()
            .chain(extra.iter().copied().filter(|name| !bound.contains(*name)))
            .collect();
        !sites(&file, path, names, &context).is_empty()
    })
}

#[cfg(test)]
fn transparent_macro_name_rebound_uncached(index: &RustIndex) -> bool {
    let names: Vec<&str> = TRANSPARENT_STD_MACROS
        .iter()
        .copied()
        .filter(|name| !BODY_SCOPED_TRANSPARENT_MACROS.contains(name))
        .collect();
    transparent_macro_name_rebound_for_names(index, &names)
}

/// Method-entry reach permits only evaluated assertion/collection macros.
/// Forwarding-transparent macros such as `matches!` can bind caller patterns,
/// and `stringify!` never evaluates its tokens, so they establish no entry.
pub(super) fn body_has_unresolved_macro_bindings(body: &str, index: &RustIndex) -> bool {
    macro_invocation_is_unestablished(
        body,
        transparent_macro_name_rebound(body, index),
        &[
            "assert",
            "assert_eq",
            "assert_ne",
            "debug_assert",
            "debug_assert_eq",
            "debug_assert_ne",
            "vec",
        ],
        None,
    )
}

/// Whether `body` invokes a macro whose expansion is not known to hold no
/// `return` (#10284). Only a bare [`TRANSPARENT_STD_MACROS`] name, with no
/// rebinding anywhere in the index, is transparent. A path-qualified macro
/// is opaque even under `std::` or `tracing::`: a crate alias
/// (`use crate as tracing;`) can route the path to an exported user macro,
/// and ripr does not resolve path roots here (#10351).
pub(super) fn caller_invokes_opaque_macro(body: &str, transparent_macros_rebound: bool) -> bool {
    macro_invocation_is_unestablished(
        body,
        transparent_macros_rebound,
        TRANSPARENT_STD_MACROS,
        None,
    )
}

/// [`caller_invokes_opaque_macro`] for a hop: an audited macro under one of
/// the hop's verified roots (`tracing::info!(..)`, `anyhow::anyhow!(..)`) is
/// transparent when its arguments do not mention `callee` (#10357).
fn hop_invokes_opaque_macro(hop: &HelperHop, callee: &str) -> bool {
    macro_invocation_is_unestablished(
        &hop.caller.body,
        hop.transparent_macros_rebound,
        TRANSPARENT_STD_MACROS,
        Some((&hop.verified_macro_roots, callee)),
    )
}

fn macro_invocation_is_unestablished(
    body: &str,
    macros_rebound: bool,
    permitted: &[&str],
    audited: Option<(&[&str], &str)>,
) -> bool {
    // Expression keywords may precede a prefix `!` (`if !(a)`, `return !(b)`);
    // any other path before `!` and a delimiter is a macro path, even with
    // whitespace between (`bail ! (qty)` is valid Rust).
    const PREFIX_KEYWORDS: &[&str] = &["if", "while", "match", "return", "in", "break", "yield"];
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    masked.match_indices('!').any(|(at, _)| {
        let is_invocation = masked.get(at + 1..).is_some_and(|rest| {
            rest.trim_start_matches(is_rust_whitespace)
                .starts_with(['(', '[', '{'])
        });
        if !is_invocation {
            return false;
        }
        let (segments, global) = macro_path_before(masked.get(..at).unwrap_or_default());
        if let Some((roots, callee)) = audited
            && !global
            && audited_macro_roots::is_verified_audited_macro(&segments, roots)
        {
            let open = masked.get(at + 1..).map_or(0, |rest| {
                at + 1 + (rest.len() - rest.trim_start_matches(is_rust_whitespace).len())
            });
            return audited_macro_roots::arguments_mention(&masked, open, callee);
        }
        let [name] = segments.as_slice() else {
            // No path is no macro; a qualified path (`dep :: r#println!`,
            // `::m!`) may name any crate's macro, so it is opaque.
            return !segments.is_empty();
        };
        if global {
            return true;
        }
        if PREFIX_KEYWORDS.contains(name) {
            return false;
        }
        let bare = name.trim_start_matches("r#");
        if audited_macro_roots::LEVELED_LOGGING_MACROS.contains(&bare) {
            // #16420: a bare logging macro is the audited one only behind a
            // verified import (the rebinding scan), and only when the helper
            // call is not in arguments that run when the level is enabled.
            let Some((_, callee)) = audited else {
                return true;
            };
            let open = masked.get(at + 1..).map_or(0, |rest| {
                at + 1 + (rest.len() - rest.trim_start_matches(is_rust_whitespace).len())
            });
            return macros_rebound
                || !permitted.contains(&bare)
                || audited_macro_roots::arguments_mention(&masked, open, callee);
        }
        macros_rebound || !permitted.contains(&bare)
    })
}

/// Whether `body` invokes `name` as a bare macro (`info!(..)`, `r#info!`),
/// by the invocation reading [`macro_invocation_is_unestablished`] uses.
fn invokes_bare_macro(body: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    masked.match_indices('!').any(|(at, _)| {
        let is_invocation = masked.get(at + 1..).is_some_and(|rest| {
            rest.trim_start_matches(is_rust_whitespace)
                .starts_with(['(', '[', '{'])
        });
        if !is_invocation {
            return false;
        }
        let (segments, global) = macro_path_before(masked.get(..at).unwrap_or_default());
        !global && matches!(segments.as_slice(), [only] if only.trim_start_matches("r#") == name)
    })
}

/// Rust's lexer whitespace (Pattern_White_Space). It includes U+200E and
/// U+200F, which `str::trim` keeps; trimming with anything narrower lets
/// `dep::\u{200E} println!` read as a bare `println!` or hides the `!` of
/// `bail!\u{200E}(qty)` from the invocation check.
fn is_rust_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{0B}'
            | '\u{0C}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// The macro path that ends `head`, read token by token from the end:
/// identifier segments (a raw one keeps its `r#`) joined by `::`
/// with any whitespace or masked comment between them. Returns the
/// segments, root first, and whether the path starts with `::`.
fn macro_path_before(head: &str) -> (Vec<&str>, bool) {
    // Any non-ASCII character other than whitespace counts as identifier
    // text, so `éprintln` stays one token instead of yielding `println`.
    let is_ident =
        |c: char| c.is_alphanumeric() || c == '_' || (!c.is_ascii() && !is_rust_whitespace(c));
    let mut segments = Vec::new();
    let mut rest = head.trim_end_matches(is_rust_whitespace);
    loop {
        let start = rest
            .char_indices()
            .rev()
            .find(|(_, c)| !is_ident(*c))
            .map_or(0, |(index, c)| index + c.len_utf8());
        if rest.get(start..).is_none_or(str::is_empty) {
            break;
        }
        // Keep a raw marker on the segment: `r#if!` is a macro, not `if`.
        let start = match rest.get(..start) {
            Some(before) if before.ends_with("r#") => start - 2,
            _ => start,
        };
        segments.push(rest.get(start..).unwrap_or_default());
        rest = rest
            .get(..start)
            .unwrap_or_default()
            .trim_end_matches(is_rust_whitespace);
        match rest.strip_suffix("::") {
            Some(before) => rest = before.trim_end_matches(is_rust_whitespace),
            None => break,
        }
        if !rest.ends_with(is_ident) {
            segments.reverse();
            return (segments, true);
        }
    }
    segments.reverse();
    (segments, false)
}

/// Whether `receiver` is exactly one receiver expression: `self`, or a
/// path-headed constructor (`Parser { .. }`, `Parser::new(..)`) whose
/// closing bracket matches the opener right after the path. Anything
/// before the path (`0 * Parser { .. }`) is not a whole receiver.
fn receiver_is_whole_expression(receiver: &str) -> bool {
    if receiver == "self" {
        return true;
    }
    let (open_char, close_char) = match receiver.chars().last() {
        Some('}') => ('{', '}'),
        Some(')') => ('(', ')'),
        _ => return false,
    };
    let mut depth = 0usize;
    for (at, ch) in receiver.char_indices().rev() {
        if ch == close_char {
            depth += 1;
        } else if ch == open_char {
            let Some(next) = depth.checked_sub(1) else {
                return false;
            };
            depth = next;
            if depth == 0 {
                let head = receiver[..at].trim_end();
                return !head.is_empty()
                    && head
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
                    && head
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
            }
        }
    }
    false
}

/// `<head>.unwrap_or_else(<handler>)` as `(head, handler)` when the call is the
/// whole of `tail` (masked text).
fn split_unwrap_or_else(tail: &str) -> Option<(&str, &str)> {
    const NEEDLE: &str = ".unwrap_or_else(";
    let tail = tail.trim();
    let positions: Vec<usize> = tail.match_indices(NEEDLE).map(|(at, _)| at).collect();
    positions.into_iter().rev().find_map(|at| {
        let open = at + NEEDLE.len() - 1;
        (matching_close(tail, open)? + 1 == tail.len())
            .then(|| (tail[..at].trim_end(), tail[open + 1..tail.len() - 1].trim()))
    })
}

/// The `.unwrap_or_else(<path>)` handlers in `caller`'s body that resolve to
/// one workspace function which only diverges (#9638).
fn diverging_handlers(
    caller: &FunctionSummary,
    callee_name: &str,
    index: &RustIndex,
) -> Vec<String> {
    const NEEDLE: &str = ".unwrap_or_else(";
    let body: &str = &caller.body;
    if !body.contains("unwrap_or_else") || !callee_returns_std_result_or_option(callee_name, index)
    {
        return Vec::new();
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    if masked.len() != body.len() {
        return Vec::new();
    }
    let mut handlers = Vec::new();
    for (at, _) in masked.match_indices(NEEDLE) {
        let open = at + NEEDLE.len() - 1;
        let Some(close) = matching_close(&masked, open) else {
            continue;
        };
        let path = masked[open + 1..close].trim();
        if !handlers.iter().any(|known| known == path) && handler_diverges(path, caller, index) {
            handlers.push(path.to_string());
        }
    }
    handlers
}

/// Whether `callee_name` is the one workspace function of its name and
/// declares a `Result<..>` or `Option<..>` return, with no workspace type of
/// either name, so `.unwrap_or_else(..)` on its result is the std method and
/// not a same-named method of a custom type.
fn callee_returns_std_result_or_option(callee_name: &str, index: &RustIndex) -> bool {
    if !callee_is_unique(callee_name, index) {
        return false;
    }
    let Some(callee) = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name)
    else {
        return false;
    };
    let Some(returned) = super::owner_pin::declared_return_type(&callee.body) else {
        return false;
    };
    let returned = returned.trim();
    ["Result", "Option"].iter().any(|std_type| {
        returned
            .strip_prefix(std_type)
            .is_some_and(|rest| rest.starts_with('<'))
            && super::owner_pin::workspace_type_name_count(std_type, index) == 0
            && index
                .files()
                .get(&callee.file)
                .is_some_and(|file| !file_rebinds_prelude_name(&file.source, std_type))
    })
}

/// Whether `source` has a `use` that binds `name` (`Result` / `Option`) to
/// anything but the standard item, or a glob import that could bring an
/// external one in (`use dep::*;`, `use dep::prelude::*;`). `use super::*;`
/// and `use self::*;` add nothing the parent module's own imports do not
/// already bring, and those are checked as part of the same file.
fn file_rebinds_prelude_name(source: &str, name: &str) -> bool {
    let std_path = |path: &str| {
        let path = path.trim_start_matches("::");
        let module = if name == "Result" { "result" } else { "option" };
        ["std", "core"]
            .iter()
            .any(|root| path == format!("{root}::{module}::{name}"))
    };
    super::reveal::flattened_use_paths(source)
        .iter()
        .any(|import| {
            if import.path.ends_with('*') {
                return !matches!(import.path.as_str(), "super::*" | "self::*");
            }
            let bound = import
                .alias
                .as_deref()
                .unwrap_or_else(|| import.path.rsplit("::").next().unwrap_or(""));
            bound == name && !std_path(&import.path)
        })
}

/// One enclosing brace block of an item: an inline `mod`, an `impl` block
/// (its header kept for the generics check), or anything else (a function
/// body, `trait`, `extern`, a block), identified by its opening brace so two
/// different blocks never compare equal.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BlockScope {
    Module(String),
    Impl(String),
    Opaque(usize),
}

/// The block scopes enclosing the `fn <name>` item declared on 1-based `line`
/// of the masked `source`, outermost first. `None` when the item cannot be
/// located on that line or the braces do not balance.
fn scopes_enclosing_fn(masked: &str, line: usize, name: &str) -> Option<Vec<BlockScope>> {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let line_start: usize = masked
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let line_text = masked.get(line_start..)?.split('\n').next()?;
    let fn_at = line_start
        + line_text.match_indices("fn").map(|(at, _)| at).find(|at| {
            let after = &line_text[at + 2..];
            !line_text[..*at].chars().next_back().is_some_and(is_word)
                && after.starts_with(char::is_whitespace)
                && after
                    .trim_start()
                    .strip_prefix(name)
                    .is_some_and(|rest| !rest.chars().next().is_some_and(is_word))
        })?;
    scopes_before(masked, fn_at)
}

/// The block scopes open at byte `offset` of the masked `source`, outermost
/// first; `None` when the braces do not balance.
fn scopes_before(masked: &str, offset: usize) -> Option<Vec<BlockScope>> {
    let mut stack: Vec<BlockScope> = Vec::new();
    for (at, character) in masked[..offset].char_indices() {
        match character {
            '{' => {
                let statement_start = masked[..at]
                    .rfind([';', '{', '}'])
                    .map_or(0, |found| found + 1);
                stack.push(classify_block_head(&masked[statement_start..at], at));
            }
            '}' => {
                stack.pop()?;
            }
            _ => {}
        }
    }
    Some(stack)
}

/// Classify the item head before a `{`: a module, an impl block, or opaque.
/// Whole-word parsing after attributes and visibility/safety qualifiers; a
/// head that is neither is opaque, so uncertainty never matches a scope.
fn classify_block_head(head: &str, brace_at: usize) -> BlockScope {
    let mut rest = head.trim();
    while let Some(attribute) = rest.strip_prefix("#[") {
        let mut depth = 1usize;
        let mut end = None;
        for (at, character) in attribute.char_indices() {
            match character {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(end) => rest = attribute[end + 1..].trim_start(),
            None => return BlockScope::Opaque(brace_at),
        }
    }
    loop {
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix("pub") {
            let after_pub = after.trim_start();
            rest = if after_pub.starts_with('(') {
                match matching_close(after_pub, 0) {
                    Some(close) => &after_pub[close + 1..],
                    None => return BlockScope::Opaque(brace_at),
                }
            } else if after.starts_with(char::is_whitespace) {
                after_pub
            } else {
                return BlockScope::Opaque(brace_at);
            };
            continue;
        }
        if let Some(after) = trimmed.strip_prefix("unsafe")
            && after.starts_with(char::is_whitespace)
        {
            rest = after;
            continue;
        }
        rest = trimmed;
        break;
    }
    let mut words = rest.split_whitespace();
    match words.next() {
        Some("mod") => match (words.next(), words.next()) {
            (Some(name), None) if is_identifier(name) => BlockScope::Module(name.to_string()),
            _ => BlockScope::Opaque(brace_at),
        },
        Some(first) if first == "impl" || first.starts_with("impl<") => {
            BlockScope::Impl(rest.to_string())
        }
        _ => BlockScope::Opaque(brace_at),
    }
}

/// The scopes other than `impl` blocks, for comparing where two items live.
fn non_impl_scopes(scopes: &[BlockScope]) -> Vec<&BlockScope> {
    scopes
        .iter()
        .filter(|scope| !matches!(scope, BlockScope::Impl(_)))
        .collect()
}

/// Whether `path` (`name` or `Type::name`) names the one workspace function
/// of its name, a free function or an inherent associated function of that
/// type, that only diverges, with no local binding, rename or foreign import
/// of the name in the caller's file. Module-qualified, generic and external
/// paths, and every closure, are refused.
fn handler_diverges(path: &str, caller: &FunctionSummary, index: &RustIndex) -> bool {
    let segments: Vec<&str> = path.split("::").collect();
    let (qualifier, name) = match segments.as_slice() {
        [name] => (None, *name),
        [qualifier, name] => (Some(*qualifier), *name),
        _ => return false,
    };
    if !is_identifier(name)
        || qualifier.is_some_and(|q| !is_identifier(q))
        || !callee_is_unique(name, index)
        || caller_rebinds_parameter(&caller.body, name)
    {
        return false;
    }
    let qualifier_type = match qualifier {
        Some("Self") => match impl_self_type(caller) {
            Some(own) => Some(own),
            None => return false,
        },
        Some(other) => Some(other.to_string()),
        None => None,
    };
    let Some(handler) = index
        .functions()
        .iter()
        .find(|function| function.name == name)
    else {
        return false;
    };
    let placed = match (&qualifier_type, &handler.item.container) {
        (None, crate::analysis::facts::FunctionContainer::Free) => true,
        (Some(ty), crate::analysis::facts::FunctionContainer::Inherent { .. }) => {
            impl_self_type(handler).as_deref() == Some(ty.as_str())
        }
        _ => false,
    };
    if !placed || handler.source_role.is_evidence_role() {
        return false;
    }
    let Some(file) = index.files().get(&caller.file) else {
        return false;
    };
    // The handler must sit in the caller's own file and inline module, so a
    // bare or type-qualified name resolves to it without an import, and the
    // caller's body must not glob-import or re-declare the name.
    let masked_file = crate::analysis::language::mask_rust_comments_and_strings(&file.source);
    let (Some(handler_scopes), Some(caller_scopes)) = (
        scopes_enclosing_fn(&masked_file, handler.start_line, &handler.name),
        scopes_enclosing_fn(&masked_file, caller.start_line, &caller.name),
    ) else {
        return false;
    };
    if handler.file != caller.file
        || non_impl_scopes(&handler_scopes) != non_impl_scopes(&caller_scopes)
        || !name_only_used_as_handler(caller, path, name)
        || qualifier
            .is_some_and(|q| !qualifier_is_workspace_type(caller, path, q, &caller_scopes, index))
    {
        return false;
    }
    let shadowed = |item: &str| {
        super::reveal::flattened_use_paths(&file.source)
            .iter()
            .any(|import| import.alias.as_deref() == Some(item))
            || super::reveal::file_imports_foreign_callee_name(
                &file.source,
                item,
                &index.package_names,
            )
    };
    if shadowed(name) || qualifier_type.as_deref().is_some_and(shadowed) {
        return false;
    }
    function_only_diverges(handler, index)
}

/// The qualifier `q` of a `q::name` handler names the workspace type, not a
/// generic parameter or a local item: it appears in the caller only as the
/// handler path's qualifier, and the enclosing `impl` header does not
/// introduce it as a generic parameter (not independently pinned by a test: a
/// same-impl generic of the type's own name does not form a bound chain).
fn qualifier_is_workspace_type(
    caller: &FunctionSummary,
    path: &str,
    qualifier: &str,
    caller_scopes: &[BlockScope],
    index: &RustIndex,
) -> bool {
    // `Self` names the enclosing impl's type: judge that type by name, with
    // the same exactly-one-type and generics conditions, without the
    // other-mention rule (`Self { .. }` is ordinary in an impl).
    let self_type = if qualifier == "Self" {
        match impl_self_type(caller) {
            Some(own) => own,
            None => return false,
        }
    } else {
        qualifier.to_string()
    };
    let qualifier = self_type.as_str();
    if (path.split("::").next() != Some("Self")
        && !name_only_used_as_handler(caller, path, qualifier))
        || super::owner_pin::workspace_type_name_count(qualifier, index) != 1
    {
        return false;
    }
    // Every enclosing `impl` block's generics, not the nearest `impl` word.
    // The exactly-one-type count above and these generics are defense in
    // depth: no test pins either on its own, since the scope and import
    // checks refuse the same fixtures.
    caller_scopes.iter().all(|scope| match scope {
        BlockScope::Impl(header) => {
            let generics = header["impl".len()..].trim_start();
            !(generics.starts_with('<')
                && matching_close_angle(generics)
                    .is_some_and(|close| contains_word(&generics[..close], qualifier)))
        }
        _ => true,
    })
}

/// Index of the `>` closing the `<` that starts `text`.
fn matching_close_angle(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in text.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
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

/// Every whole-word mention of `name` in the caller (signature and body) is
/// the handler argument `path` of an `.unwrap_or_else(path)` call, and the
/// body glob-imports nothing: a parameter, nested `fn`/`const`/`static`/`let`
/// or glob-imported item of that name would be the one the call resolves to.
fn name_only_used_as_handler(caller: &FunctionSummary, path: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&caller.body);
    if masked.contains("::*") {
        return false;
    }
    let call = format!(".unwrap_or_else({path})");
    let rest = masked.replace(&call, ".unwrap_or_else()");
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    !rest.match_indices(name).any(|(at, _)| {
        !rest[..at].chars().next_back().is_some_and(is_word)
            && !rest[at + name.len()..].chars().next().is_some_and(is_word)
    })
}

/// Whether any indexed file declares or renames an item named `std` (a
/// `mod std`, `use x as std`, `extern crate x as std`, a local `fn std`, ...),
/// so a `std::process::..` path may not name the standard library.
fn std_name_rebound(index: &RustIndex) -> bool {
    const DECLARERS: &[&str] = &[
        "mod", "as", "struct", "enum", "fn", "const", "static", "type", "union", "trait", "let",
        "crate",
    ];
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    index.files().values().any(|file| {
        if !file.source.contains("std") {
            return false;
        }
        // Any `use` item whose bound name is `std` and whose path is not the
        // bare `std` crate (`use ext::std;`, `use ext::{a, std};`,
        // `use crate::std;`, `use ::ext::std;`).
        if super::reveal::flattened_use_paths(&file.source)
            .iter()
            .any(|import| {
                let bound = import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.path.rsplit("::").next().unwrap_or(""));
                bound == "std" && import.path.trim_start_matches("::") != "std"
            })
        {
            return true;
        }
        let masked = crate::analysis::language::mask_rust_comments_and_strings(&file.source);
        masked.match_indices("std").any(|(at, _)| {
            !masked[..at].chars().next_back().is_some_and(is_word)
                && !masked[at + 3..].chars().next().is_some_and(is_word)
                && masked[..at]
                    .split_whitespace()
                    .next_back()
                    .is_some_and(|previous| DECLARERS.contains(&previous))
        })
    })
}

/// Whether `function` can never return normally: its whole body is one
/// unconditional `panic!`-family macro or process exit. A `-> !` signature is
/// not read: a function returning `!` does not type-check as an
/// `unwrap_or_else` handler for a value-returning forwarder.
fn function_only_diverges(function: &FunctionSummary, index: &RustIndex) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&function.body);
    let (Some(open), Some(close)) = (masked.find('{'), masked.rfind('}')) else {
        return false;
    };
    if close <= open {
        return false;
    }
    let statement = masked[open + 1..close].trim();
    let statement = statement.strip_suffix(';').unwrap_or(statement).trim();
    let macro_call = ["panic!", "unreachable!", "unimplemented!", "todo!"]
        .iter()
        .find(|name| statement.starts_with(**name))
        .is_some_and(|name| {
            let rest = &statement[name.len()..];
            rest.starts_with(['(', '[', '{'])
                && matching_close(rest, 0).is_some_and(|end| end + 1 == rest.len())
        });
    if macro_call {
        return !transparent_macro_name_rebound(&function.body, index);
    }
    !std_name_rebound(index)
        && ["std::process::abort", "std::process::exit"]
            .iter()
            .any(|name| {
                statement.strip_prefix(name).is_some_and(|rest| {
                    rest.starts_with('(')
                        && matching_close(rest, 0).is_some_and(|end| end + 1 == rest.len())
                })
            })
}

fn caller_tail_forwards_call(
    caller: &FunctionSummary,
    callee: &str,
    call_text: &str,
    diverging_handlers: &[String],
    integer_offset: bool,
    crate_qualifier: Option<&str>,
) -> bool {
    let body: &str = &caller.body;
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    if masked.len() != body.len() || callee.is_empty() {
        return false;
    }
    let (Some(open), Some(close)) = (masked.find('{'), masked.rfind('}')) else {
        return false;
    };
    if close <= open {
        return false;
    }
    let inner = &masked[open + 1..close];
    if inner.contains('?') || contains_word(inner, "return") {
        return false;
    }
    // The tail starts after the last depth-0 `;`.
    let mut depth = 0usize;
    let mut tail_start = 0usize;
    for (at, character) in inner.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            ';' if depth == 0 => tail_start = at + 1,
            _ => {}
        }
    }
    if depth != 0 {
        return false;
    }
    let Some(raw_inner) = body.get(open + 1..close) else {
        return false;
    };
    let tail = inner[tail_start..].trim();
    let lead = inner[tail_start..].len() - inner[tail_start..].trim_start().len();
    let Some(raw_tail) = raw_inner.get(tail_start + lead..tail_start + lead + tail.len()) else {
        return false;
    };
    // #9638: `<call>.unwrap_or_else(<handler>)` hands the call's `Ok` value
    // through unchanged when the handler is a path to a workspace function
    // that only diverges; any other handler substitutes a value.
    let tail = match split_unwrap_or_else(tail) {
        Some((head, handler)) => {
            if !diverging_handlers.iter().any(|known| known == handler) {
                return false;
            }
            head
        }
        None => tail,
    };
    // #11401: a cross-crate hop forwards only when the tail is exactly the
    // call spelled through its one crate name; none of the bare-name tail
    // shapes below apply to it.
    // The hop admits one mention of the callee, spelled through the crate
    // name or (after a `use` by name) bare; the tail must be exactly it.
    if let Some(qualifier) = crate_qualifier {
        return is_exact_call(tail, callee)
            || tail
                .strip_prefix(qualifier)
                .and_then(|rest| rest.strip_prefix("::"))
                .is_some_and(|rest| is_exact_call(rest, callee));
    }
    if is_exact_call(tail, callee) {
        return true;
    }
    if integer_offset && is_integer_offset_of_call(tail, callee) {
        return true;
    }
    // #5352: the identity-bound method hop forwards when the tail is
    // exactly that hop's method call (`self.secs()`,
    // `Parser { n }.total()`), or that call wrapped in one constructor
    // (`Some(Parser { .. }.parse())`). The hop's recorded call text
    // must itself be a method call site: a direct-call hop whose tail
    // merely contains the call (`unit_cents(qty) + 1`) never forwards
    // through this branch. The tail receiver must bind to the same
    // owner type the recorded site binds to: the recorded receiver
    // already passed `method_site_binds`, so it names that type
    // (`self` in the callee's impl, or the constructed type itself);
    // a tail call on any other receiver forwards a different owner's
    // result and earns no credit (#8633 review).
    if let Some((_, recorded_receiver)) = method_call_site(call_text, callee)
        && let Some(callee_type) = match &recorded_receiver {
            MethodReceiver::SelfReceiver => impl_self_type(caller),
            MethodReceiver::Constructed(ty) => Some(ty.clone()),
        }
        && let Some((paren, tail_receiver)) = method_call_site(tail, callee)
        && receiver_binds_to_type(caller, &tail_receiver, &callee_type)
        && let Some(close) = matching_close(tail, paren)
    {
        let after = tail[close + 1..].trim();
        // A wrapped tail is only the `Some(..)` / `Ok(..)` constructor
        // form: any other outer call may transform the hop's result.
        let wrapped = after == ")" && (tail.starts_with("Some(") || tail.starts_with("Ok("));
        // Nothing may precede the receiver expression (`0 * self.secs()`
        // transforms the hop's result): the receiver starts the tail, or
        // starts right after the one `Some(` / `Ok(` wrapper.
        let dot = paren.saturating_sub(callee.len() + 1);
        let receiver_text = if wrapped {
            tail[..dot]
                .trim()
                .strip_prefix("Some(")
                .or_else(|| tail[..dot].trim().strip_prefix("Ok("))
        } else {
            Some(tail[..dot].trim())
        };
        if (after.is_empty() || wrapped)
            && receiver_text.is_some_and(|text| receiver_is_whole_expression(text.trim()))
        {
            return true;
        }
    }
    let Some(after_if) = tail.strip_prefix("if ") else {
        return false;
    };
    let base = tail.len() - after_if.len();
    let Some(then_open) = after_if.find('{') else {
        return false;
    };
    let condition = after_if[..then_open].trim();
    let condition = condition.strip_prefix('!').unwrap_or(condition).trim();
    if !is_exact_call(condition, callee) {
        return false;
    }
    let then_open = base + then_open;
    let Some(then_close) = matching_close(tail, then_open) else {
        return false;
    };
    let rest = &tail[then_close + 1..];
    let Some(after_else) = rest.trim_start().strip_prefix("else") else {
        return false;
    };
    let else_open_rel = after_else.len() - after_else.trim_start().len();
    if !after_else[else_open_rel..].starts_with('{') {
        return false;
    }
    let else_open = tail.len() - after_else.len() + else_open_rel;
    let Some(else_close) = matching_close(tail, else_open) else {
        return false;
    };
    if !tail[else_close + 1..].trim().is_empty() {
        return false;
    }
    match (
        raw_tail.get(then_open + 1..then_close),
        raw_tail.get(else_open + 1..else_close),
    ) {
        // Both branches must be distinct literals (#6780 review B3): a
        // computed branch (`qty / 2`) can equal the other at the boundary.
        (Some(then_raw), Some(else_raw)) => {
            match (strict_literal(then_raw), strict_literal(else_raw)) {
                (Some(then_value), Some(else_value)) => {
                    literal_values_differ(&then_value, &else_value)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether two `strict_literal` texts denote different values (#6780
/// review round 2). Integers compare by value (`05` equals `5`); a string
/// or char literal with an escape may spell another literal's value
/// (`"\x61"` is `"a"`), so it never counts as distinct (fail closed).
fn literal_values_differ(left: &str, right: &str) -> bool {
    let is_integer = |text: &str| text.chars().all(|ch| ch.is_ascii_digit());
    if is_integer(left) && is_integer(right) {
        let value = |text: &str| {
            let digits = text.trim_start_matches('0');
            if digits.is_empty() {
                "0".to_string()
            } else {
                digits.to_string()
            }
        };
        return value(left) != value(right);
    }
    if left.contains('\\') || right.contains('\\') {
        return false;
    }
    left != right
}

/// Whether `body` (a caller's full text) rebinds or assigns `parameter`
/// after its signature (#6780 review B1): a `let` pattern, a closure
/// parameter list, a `for` pattern, a match-arm or `@` pattern, or a plain
/// or compound assignment naming it. A rebound parameter no longer holds
/// the caller's input, so the test's argument cannot bind through it.
pub(crate) fn caller_rebinds_parameter(body: &str, parameter: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return true;
    };
    let inner = &masked[open + 1..];
    let word_at = |text: &str, at: usize| {
        let before = text[..at].chars().next_back();
        let after = text[at + parameter.len()..].chars().next();
        !before.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !after.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    let mentions = |segment: &str| {
        segment
            .match_indices(parameter)
            .any(|(at, _)| word_at(segment, at))
    };
    for (at, _) in inner.match_indices(parameter) {
        if !word_at(inner, at) {
            continue;
        }
        let after = inner[at + parameter.len()..].trim_start();
        let assigns =
            (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
                || ["+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="]
                    .iter()
                    .any(|op| after.starts_with(op))
                || after.starts_with('@');
        if assigns {
            return true;
        }
    }
    // `let` patterns: the text between `let` and its `=` or `;`.
    for (at, _) in inner.match_indices("let") {
        if inner[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            continue;
        }
        let rest = &inner[at + 3..];
        let end = rest.find(['=', ';']).unwrap_or(rest.len());
        if mentions(&rest[..end]) {
            return true;
        }
    }
    // `for <pattern> in`.
    for (at, _) in inner.match_indices("for ") {
        let rest = &inner[at + 4..];
        if let Some(end) = rest.find(" in ")
            && mentions(&rest[..end])
        {
            return true;
        }
    }
    // Match-arm patterns: the text before each `=>` back to the enclosing
    // `{` or a top-level `,`, cut at a top-level `if` guard. A guard only
    // reads the parameter (`n if n > qty =>`); the pattern before it can
    // bind it (`Some(qty) if .. =>`, `Foo { qty } =>`).
    let parsed_arms = match_arm_patterns_bind(body, parameter);
    if parsed_arms == Some(true) {
        return true;
    }
    for (at, _) in inner.match_indices("=>").filter(|_| parsed_arms.is_none()) {
        let start = match_arm_start(&inner[..at]);
        let arm = &inner[start..at];
        // A comma-less block arm before this one (`None => if f { 1 } else
        // { 2 } Some(qty) =>`) leaves its own `=>` and `if` in the arm
        // text, which could cut this arm's pattern away (#6780 review
        // round 2): when that arm text names the parameter at all, answer
        // "rebinds" (fail closed). Rustfmt writes block arms without
        // commas, so an arm text that never names it stays forwarding.
        if (has_top_level_arrow(arm) && mentions(arm)) || mentions(match_arm_pattern(arm)) {
            return true;
        }
    }
    // Closure parameter lists `|..|` on one line (`||` is not one).
    for line in inner.lines() {
        let pipes: Vec<usize> = line
            .match_indices('|')
            .map(|(index, _)| index)
            .filter(|index| !line[..*index].ends_with('|') && !line[index + 1..].starts_with('|'))
            .collect();
        for pair in pipes.chunks(2) {
            if let [left, right] = pair
                && mentions(&line[left + 1..*right])
            {
                return true;
            }
        }
    }
    false
}

/// Parser-backed match-arm reading (#10357 item 4): `Some(binds)` when
/// `body` parses cleanly and no macro call's tokens hold a `=>` the parser
/// cannot read as an arm, `None` otherwise (the lexical scan then decides).
/// An arm binds the parameter when its pattern, not its guard or its body,
/// holds an identifier pattern of that name, so a comma-less block arm that
/// only reads the parameter (`0 => { qty + 1 }`) no longer refuses the arms
/// after it.
fn match_arm_patterns_bind(body: &str, parameter: &str) -> Option<bool> {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast::{self, HasName};
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
    let root = parse.tree();
    // A pattern macro (`bind!(qty) =>`) can bind any name once expanded.
    let pattern_macro = root
        .syntax()
        .descendants()
        .any(|node| ast::MacroPat::can_cast(node.kind()));
    let opaque_arms = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter_map(|call| call.token_tree())
        .any(|tree| token_tree_holds_arrow(&tree));
    if pattern_macro || opaque_arms {
        return None;
    }
    let parameter = parameter.trim_start_matches("r#");
    Some(
        root.syntax()
            .descendants()
            .filter_map(ast::MatchArm::cast)
            .filter_map(|arm| arm.pat())
            .any(|pat| {
                pat.syntax()
                    .descendants()
                    .filter_map(ast::IdentPat::cast)
                    .filter_map(|ident| ident.name())
                    .any(|name| name.text().trim_start_matches("r#") == parameter)
            }),
    )
}

/// Whether a macro call's tokens hold `=>` punctuation (one token, or `=`
/// directly followed by `>`). String literals and comments are single
/// tokens, so a log message such as `"qty => {qty}"` holds no arrow.
fn token_tree_holds_arrow(tree: &ra_ap_syntax::ast::TokenTree) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind, T};
    let tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .collect();
    tokens.iter().enumerate().any(|(at, token)| {
        token.kind() == T![=>]
            || (token.kind() == T![=]
                && tokens
                    .get(at + 1)
                    .is_some_and(|next| next.kind() == SyntaxKind::R_ANGLE))
    })
}

/// Where the match arm ending at the end of `before` starts: after the
/// nearest unmatched opening bracket or top-level `,`, scanning backward so
/// a struct pattern's own braces (`Foo { qty }`) stay inside the arm. A
/// preceding block arm without a comma is kept in the arm text, which can
/// only report a rebinding, never hide one.
fn match_arm_start(before: &str) -> usize {
    let mut depth = 0usize;
    for (at, character) in before.char_indices().rev() {
        match character {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth == 0 => return at + 1,
            '(' | '[' | '{' => depth -= 1,
            ',' if depth == 0 => return at + 1,
            _ => {}
        }
    }
    0
}

/// Whether `text` holds a `=>` outside any bracket.
fn has_top_level_arrow(text: &str) -> bool {
    let mut depth = 0usize;
    for (at, character) in text.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 && text[at..].starts_with("=>") => return true,
            _ => {}
        }
    }
    false
}

/// The pattern part of a match arm: `arm` before its last `if` keyword
/// outside any bracket. Patterns cannot contain `if`, so the last top-level
/// one opens the guard; without a guard the whole arm is the pattern.
fn match_arm_pattern(arm: &str) -> &str {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut depth = 0usize;
    let mut guard = None;
    for (at, character) in arm.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            'i' if depth == 0
                && arm[at..].starts_with("if")
                && !arm[..at].chars().next_back().is_some_and(is_word)
                && !arm[at + 2..].chars().next().is_some_and(is_word) =>
            {
                guard = Some(at);
            }
            _ => {}
        }
    }
    guard.map_or(arm, |at| &arm[..at])
}

/// `text` is exactly one direct call of `callee` (nothing before or after).
fn is_exact_call(text: &str, callee: &str) -> bool {
    if direct_call_paren(text, callee) != Some(0) {
        return false;
    }
    matching_close(text, callee.len()).is_some_and(|close| close + 1 == text.len())
}

/// Index of the bracket closing the one opened at `open` (masked text).
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in text.char_indices().skip_while(|(at, _)| *at < open) {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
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

pub(super) fn is_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !after.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::facts::FunctionSourceRole;
    use crate::analysis::facts::{CallFact, FileFacts, FunctionImplContext, FunctionSummary};
    use crate::domain::{RelationReason, SymbolId};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn test_summary_calling(name: &str, text: &str) -> crate::analysis::facts::TestSummary {
        crate::analysis::facts::TestSummary {
            name: "calls".to_string(),
            file: PathBuf::from("tests/chain.rs"),
            start_line: 1,
            end_line: 3,
            body: text.into(),
            calls: vec![CallFact {
                name: name.to_string(),
                line: 2,
                text: text.to_string().into(),
            }]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    fn function(file: &str, name: &str, calls: &[(&str, &str)]) -> FunctionSummary {
        FunctionSummary {
            id: SymbolId(format!("{file}::{name}")),
            name: name.to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 3,
            body: format!("pub fn {name}(input: &str) -> bool {{ true }}").into(),
            calls: calls
                .iter()
                .map(|(callee, text)| CallFact {
                    line: 2,
                    name: callee.to_string(),
                    text: text.to_string().into(),
                })
                .collect(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        }
    }

    fn index(functions: Vec<FunctionSummary>) -> RustIndex {
        index_with_tests(functions, Vec::new())
    }

    fn index_with_tests(
        functions: Vec<FunctionSummary>,
        tests: Vec<crate::analysis::facts::TestSummary>,
    ) -> RustIndex {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions,
            tests,
            ..Default::default()
        })
    }

    #[test]
    fn one_hop_chain_resolves_with_arguments() -> Result<(), String> {
        let owner = function("src/lib.rs", "is_word_start", &[]);
        let caller = function(
            "src/lib.rs",
            "classify",
            &[("is_word_start", "is_word_start(input, 0)")],
        );
        let idx = index(vec![owner, caller]);
        let chain = resolve_chain("is_word_start", &idx, true, &[]);
        if chain.hops.is_empty() {
            return Err(format!(
                "expected a resolved hop, stopped: {:?}",
                chain.stop_above
            ));
        }
        assert_eq!(chain.hops[0].caller.name, "classify");
        assert_eq!(
            chain.hops[0].arguments,
            vec!["input".to_string(), "0".to_string()]
        );
        assert_eq!(chain.entry_name(), Some("classify"));
        Ok(())
    }

    #[test]
    fn non_unique_callee_stops_by_name() -> Result<(), String> {
        let a = function("src/a.rs", "helper", &[]);
        let b = function("src/b.rs", "helper", &[]);
        let idx = index(vec![a, b]);
        let chain = resolve_chain("helper", &idx, true, &[]);
        assert!(chain.hops.is_empty());
        assert_eq!(uniqueness_refusal_callee(&chain), Some("helper"));
        assert!(
            chain
                .stop_above
                .as_ref()
                .is_some_and(|edge| edge.contains("not a unique function"))
        );
        Ok(())
    }

    // #9086: the memoized import answer is keyed by the name and the package
    // names as well as the source, so one source asked under two names or two
    // package sets inside a run scope gets each its own answer.
    #[test]
    fn scoped_import_answers_are_keyed_by_name_and_package_names() {
        let source = "use serde::parse;\nfn t() { parse(); other(); }\n";
        let mut foreign = index_with_tests(vec![], vec![]);
        foreign.package_names = std::collections::BTreeSet::new();
        let mut own = index_with_tests(vec![], vec![]);
        own.package_names = ["serde".to_string()].into_iter().collect();
        let ask = |index: &RustIndex, name: &str| source_imports_foreign_entry(index, source, name);
        let unscoped = [
            ask(&foreign, "parse"),
            ask(&foreign, "other"),
            ask(&own, "parse"),
            ask(&own, "other"),
        ];
        assert_eq!(unscoped, [true, false, false, false]);
        let _scope = crate::analysis::syntax::run_memo::enter();
        // Two passes: the second is served from the scope.
        for _ in 0..2 {
            let scoped = [
                ask(&foreign, "parse"),
                ask(&foreign, "other"),
                ask(&own, "parse"),
                ask(&own, "other"),
            ];
            assert_eq!(scoped, unscoped);
        }
    }

    // #9086: inside a scope the same (source, name, package names) query scans
    // the source once. #11738: so does every other name or package set, since
    // one scan of a source's macro sites answers all of them; a diff that
    // changes many functions of one file asks about a new name per function.
    #[test]
    fn scoped_import_answer_scans_once_per_source() {
        // #9217: `macro_may_define_item_named` skips `MacroSites::scan` when
        // the source has no `!`. Keep a bang so this pin still measures
        // scan-once-per-distinct-query, not the skip. The unused
        // `macro_rules!` does not rebind `parse` or `other`.
        let source = concat!(
            "macro_rules! unused { () => {}; }\n",
            "fn parse(x: u8) -> u8 { x }\n",
            "fn t() { parse(1); other(2); }\n",
        );
        let plain = index_with_tests(vec![], vec![]);
        let mut with_package = index_with_tests(vec![], vec![]);
        with_package.package_names = ["serde".to_string()].into_iter().collect();
        let scans = || super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
        let scope = crate::analysis::syntax::run_memo::enter();
        super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
        let first = source_imports_foreign_entry(&plain, source, "parse");
        assert_eq!(scans(), 1, "the first ask scans the source");
        let second = source_imports_foreign_entry(&plain, source, "parse");
        assert_eq!(first, second);
        assert_eq!(scans(), 1, "the repeated ask is served from the scope");
        let other = source_imports_foreign_entry(&plain, source, "other");
        assert_eq!(scans(), 1, "another name reads the same scan");
        let packaged = source_imports_foreign_entry(&with_package, source, "parse");
        assert_eq!(scans(), 1, "another package set reads the same scan");
        let edited = format!("{source}fn later() {{}}\n");
        source_imports_foreign_entry(&plain, &edited, "parse");
        assert_eq!(scans(), 2, "another source is a new scan");
        drop(scope);
        // The memoized answers are the unscoped ones, and nothing is kept
        // once the scope ends.
        super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
        assert_eq!(source_imports_foreign_entry(&plain, source, "parse"), first);
        assert_eq!(source_imports_foreign_entry(&plain, source, "other"), other);
        assert_eq!(
            source_imports_foreign_entry(&with_package, source, "parse"),
            packaged
        );
        assert_eq!(scans(), 3, "outside a scope every ask scans");
    }

    // #7080: tests that call the ambiguous name enter the refused chain;
    // tests that only call a unique wrapper of it do not.
    #[test]
    fn uniqueness_stop_names_the_ambiguous_entry_tests_call() {
        let owner = function("src/op.rs", "op", &[]);
        let parse = function("src/parse.rs", "parse", &[("op", "op(bytes)")]);
        let twin = function("src/other.rs", "parse", &[]);
        let with_test = |call: &str, text: &str| {
            let mut test = test_summary_calling(call, text);
            test.name = format!("calls_{call}");
            test
        };
        let calling_parse = index_with_tests(
            vec![owner.clone(), parse.clone(), twin.clone()],
            vec![with_test("parse", "parse(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_parse, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_parse),
            Some("parse")
        );

        let from_str = function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        let calling_from_str = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                from_str,
                from_str_twin,
            ],
            vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_from_str, true, &[]);
        assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_from_str),
            Some("from_str")
        );

        let outer = function("src/lib.rs", "outer", &[("inner", "internal::inner(a, b)")]);
        let inner = function("src/internal.rs", "inner", &[]);
        let inner_twin = function("src/lib.rs", "inner", &[]);
        let calling_outer = index_with_tests(
            vec![inner, inner_twin, outer],
            vec![with_test("outer", "outer(10, 3)")],
        );
        let chain = resolve_chain("inner", &calling_outer, true, &[]);
        assert_eq!(uniqueness_refusal_callee(&chain), Some("inner"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_outer),
            None,
            "a unique wrapper of a non-unique helper is not an ambiguous entry"
        );

        let calling_receiver = index_with_tests(
            vec![owner.clone(), parse.clone(), twin.clone()],
            vec![with_test("parse", "req.parse()")],
        );
        let chain = resolve_chain("op", &calling_receiver, true, &[]);
        assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_receiver),
            None,
            "a receiver call of the same name is not the ambiguous entry"
        );
        let calling_raw_receiver = index_with_tests(
            vec![owner.clone(), parse.clone(), twin.clone()],
            vec![with_test("parse", r#"req.r#parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_raw_receiver, true, &[]);
        assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_raw_receiver),
            None,
            "a raw-identifier receiver of the same name is not the ambiguous entry"
        );
        let mut raw_foreign_parse = parse.clone();
        raw_foreign_parse.impl_context = FunctionImplContext::Free;
        let mut raw_foreign_twin = twin.clone();
        raw_foreign_twin.impl_context = FunctionImplContext::Free;
        let calling_raw_foreign = index_with_tests(
            vec![owner.clone(), raw_foreign_parse, raw_foreign_twin],
            vec![with_test("parse", r#"foreign::r#parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_raw_foreign, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_raw_foreign),
            None,
            "a raw-identifier foreign path is not a free-function entry"
        );
        let calling_bare_raw = index_with_tests(
            vec![owner.clone(), parse.clone(), twin.clone()],
            vec![with_test("parse", r#"r#parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_bare_raw, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_bare_raw),
            Some("parse"),
            "bare r#parse is still the ambiguous entry"
        );
        assert!(test_call_invokes_named_entry(
            "Version::parse(\">=1.0\")",
            "parse"
        ));
        assert!(test_call_invokes_named_entry(r#"parse (">=1.0")"#, "parse"));
        assert!(test_call_invokes_named_entry(
            r#"parse::<&str>(">=1.0")"#,
            "parse"
        ));
        assert!(test_call_invokes_named_entry(
            "Version::parse::<&str>(v)",
            "parse"
        ));
        assert!(!test_call_invokes_named_entry("req.parse()", "parse"));
        assert!(test_call_invokes_named_entry(
            r#"match parse(">=1.0") { _ => {} }"#,
            "parse"
        ));
        assert!(
            !test_call_invokes_named_entry("fn parse() {}", "parse"),
            "a fn item is not a free-function entry"
        );
        assert!(
            !test_call_invokes_named_entry("pub(crate) async fn parse() {}", "parse"),
            "a qualified fn item is not a free-function entry"
        );
        assert!(test_call_invokes_named_entry("return parse(x)", "parse"));
        assert!(test_call_invokes_named_entry(
            "if parse(x).is_err()",
            "parse"
        ));
        assert!(test_call_invokes_named_entry("::parse(\">=1.0\")", "parse"));
        assert!(test_call_invokes_named_entry(
            "foreign::Parser::<u8>::parse(value)",
            "parse"
        ));
        assert!(
            !test_call_invokes_named_entry("req. parse()", "parse"),
            "whitespace after a receiver dot is still a receiver call"
        );
        assert!(
            !test_call_invokes_named_entry(r#"req.r#parse(">=1.0")"#, "parse"),
            "a raw-identifier receiver is still a receiver call (#7270)"
        );
        assert!(
            test_call_invokes_named_entry(r#"r#parse(">=1.0")"#, "parse"),
            "bare r#parse is the same identifier as parse (#7270 / #7080)"
        );
        assert!(
            !test_call_invokes_named_entry("fn r#parse() {}", "parse"),
            "fn r#parse is still an item, not a free-function entry"
        );
        assert!(
            !test_call_invokes_named_entry(
                r#"req.parse(); assert_eq!(message, "parse(")"#,
                "parse"
            ),
            "a string occurrence of parse( is not the free-function entry"
        );
        assert!(
            !test_call_invokes_named_entry("req.parse(); // parse(", "parse"),
            "a comment occurrence of parse( is not the free-function entry"
        );

        let receiver_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "req.parse()")]);
        let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        let calling_from_str_receiver = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                receiver_from_str,
                from_str_twin,
            ],
            vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_from_str_receiver, true, &[]);
        assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_from_str_receiver),
            None,
            "a non-unique wrapper that only receiver-calls the helper is not an entry"
        );

        let mut workspace_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        workspace_from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let calling_foreign = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                workspace_from_str,
                workspace_from_str_twin,
            ],
            vec![with_test("from_str", "serde_json::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_foreign, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_foreign),
            None,
            "an unrelated qualified from_str is not the workspace entry"
        );

        let foreign_wrapper = function(
            "src/from_str.rs",
            "from_str",
            &[("parse", "serde_json::parse(text)")],
        );
        let mut parse_free = parse.clone();
        parse_free.impl_context = FunctionImplContext::Free;
        let mut twin_free = twin.clone();
        twin_free.impl_context = FunctionImplContext::Free;
        let from_str_twin_foreign = function("src/other_from_str.rs", "from_str", &[]);
        let calling_foreign_wrapper = index_with_tests(
            vec![
                owner.clone(),
                parse_free,
                twin_free,
                foreign_wrapper,
                from_str_twin_foreign,
            ],
            vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_foreign_wrapper, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_foreign_wrapper),
            None,
            "a wrapper that only foreign-qualifies parse is not an entry"
        );

        let mut local_wrapper =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        local_wrapper.nested_fn_names = vec!["parse".to_string()].into();
        let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        let calling_local_wrapper = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                local_wrapper,
                from_str_twin,
            ],
            vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_local_wrapper, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_local_wrapper),
            None,
            "a wrapper-local parse binding is not the refused helper"
        );

        let mut fallback = with_test("parse", "parse(\">=1.0\")");
        fallback.file = PathBuf::from("tests/fallback.rs");
        fallback.body = "fn parse() {}\nparse(\">=1.0\")".into();
        fallback.calls[0].line = 2;
        let calling_fallback = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner.clone(), parse.clone(), twin.clone()],
            tests: vec![fallback],
            files: BTreeMap::from([(
                PathBuf::from("tests/fallback.rs"),
                FileFacts {
                    path: PathBuf::from("tests/fallback.rs"),
                    source: "fn parse() {}\nparse(\">=1.0\")".into(),
                    used_lexical_fallback: true,
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let chain = resolve_chain("op", &calling_fallback, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_fallback),
            None,
            "a lexical-fallback local fn parse is not the workspace entry"
        );

        let mut imported = with_test("from_str", "from_str(\">=1.0\")");
        imported.body = "use serde_json::from_str;\nfrom_str(\">=1.0\")".into();
        let calling_imported = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]),
                function("src/other_from_str.rs", "from_str", &[]),
            ],
            vec![imported],
        );
        let chain = resolve_chain("op", &calling_imported, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_imported),
            None,
            "a foreign import of from_str is not the workspace entry"
        );

        let mut imported_qualified = with_test("from_str", "VersionReq::from_str(\">=1.0\")");
        imported_qualified.body =
            "use serde_json::from_str;\nVersionReq::from_str(\">=1.0\")".into();
        let mut workspace_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        workspace_from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let calling_imported_qualified = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                workspace_from_str,
                workspace_from_str_twin,
            ],
            vec![imported_qualified],
        );
        let chain = resolve_chain("op", &calling_imported_qualified, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_imported_qualified),
            Some("from_str"),
            "a foreign import does not shadow VersionReq::from_str"
        );

        let mut local_and_qualified = with_test("from_str", "VersionReq::from_str(\">=1.0\")");
        local_and_qualified.nested_fn_names = vec!["from_str".to_string()].into();
        let mut workspace_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        workspace_from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let calling_local_and_qualified = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                workspace_from_str,
                workspace_from_str_twin,
            ],
            vec![local_and_qualified],
        );
        let chain = resolve_chain("op", &calling_local_and_qualified, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_local_and_qualified),
            Some("from_str"),
            "a local from_str binding does not shadow VersionReq::from_str"
        );

        let mut wrapping_imported_parse =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        wrapping_imported_parse.body = "use serde_json::parse;\nparse(text)".into();
        wrapping_imported_parse.impl_context = FunctionImplContext::Free;
        let calling_wrapping_imported = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                wrapping_imported_parse,
                function("src/other_from_str.rs", "from_str", &[]),
            ],
            vec![with_test("from_str", "from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_wrapping_imported, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_wrapping_imported),
            None,
            "a wrapper that imports foreign parse is not an extras entry"
        );

        let mut parse_free = parse.clone();
        parse_free.impl_context = FunctionImplContext::Free;
        let mut twin_free = twin.clone();
        twin_free.impl_context = FunctionImplContext::Free;
        let calling_generic = index_with_tests(
            vec![owner.clone(), parse_free, twin_free],
            vec![with_test("parse", "foreign::Parser::<u8>::parse(value)")],
        );
        let chain = resolve_chain("op", &calling_generic, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_generic),
            None,
            "a generic-qualified foreign parse is not a free-function entry"
        );

        let mut wrapping_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        wrapping_from_str.impl_context = FunctionImplContext::Free;
        let mut associated_from_str = function("src/version_req.rs", "from_str", &[]);
        associated_from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let calling_associated_sibling = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                wrapping_from_str,
                associated_from_str,
            ],
            vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
        );
        let chain = resolve_chain("op", &calling_associated_sibling, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_associated_sibling),
            None,
            "VersionReq::from_str must not credit a free from_str wrapper"
        );

        let mut workspace_from_str =
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        workspace_from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
        workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        for text in [
            r#"serde_json::from_str(a); VersionReq::from_str(b)"#,
            r#"VersionReq::from_str(b); serde_json::from_str(a)"#,
        ] {
            let calling_same_line = index_with_tests(
                vec![
                    owner.clone(),
                    parse.clone(),
                    twin.clone(),
                    workspace_from_str.clone(),
                    workspace_from_str_twin.clone(),
                ],
                vec![with_test("from_str", text)],
            );
            let chain = resolve_chain("op", &calling_same_line, true, &[]);
            assert_eq!(
                ambiguous_helper_entry_called_by_tests(&chain, &calling_same_line),
                Some("from_str"),
                "a later workspace from_str on the same line still enters: {text}"
            );
        }

        let mut free_parse = parse.clone();
        free_parse.impl_context = FunctionImplContext::Free;
        let mut free_twin = twin.clone();
        free_twin.impl_context = FunctionImplContext::Free;
        let calling_fn_item = index_with_tests(
            vec![owner.clone(), free_parse, free_twin],
            vec![with_test(
                "parse",
                "fn parse() { prop_assert_eq!(super::parse(1), 1); }",
            )],
        );
        let chain = resolve_chain("op", &calling_fn_item, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_fn_item),
            None,
            "a fn item on CallFact.text is not a free-function entry"
        );

        let mut local_parse = with_test("parse", "parse(\">=1.0\")");
        local_parse.nested_fn_names = vec!["parse".to_string()].into();
        let calling_local = index_with_tests(vec![owner, parse, twin], vec![local_parse]);
        let chain = resolve_chain("op", &calling_local, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_local),
            None,
            "a test-local fn parse is not the workspace entry"
        );
    }

    // #7268: the uniqueness-stop name is `parse`, but the hop is `A::parse`.
    // `B::parse` must not credit that hop; bare `parse(` and `A::parse(` still
    // enter. Distinct Impl contexts establish the specific functions.
    #[test]
    fn uniqueness_stop_does_not_credit_qualified_sibling_of_the_hop() {
        let owner = function("src/op.rs", "op", &[]);
        let mut hop = function("src/a.rs", "parse", &[("op", "op(bytes)")]);
        hop.impl_context = FunctionImplContext::Impl {
            self_type: "A".to_string(),
        };
        let mut sibling = function("src/b.rs", "parse", &[]);
        sibling.impl_context = FunctionImplContext::Impl {
            self_type: "B".to_string(),
        };
        let with_test = |call: &str, text: &str| {
            let mut test = test_summary_calling(call, text);
            test.name = format!("calls_{call}");
            test
        };

        let calling_sibling = index_with_tests(
            vec![owner.clone(), hop.clone(), sibling.clone()],
            vec![with_test("parse", r#"B::parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_sibling, true, &[]);
        assert_eq!(
            chain.hops.len(),
            1,
            "A::parse remains the unique caller of op"
        );
        assert_eq!(chain.hops[0].caller.name, "parse");
        assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_sibling),
            None,
            "B::parse must not credit the A::parse hop"
        );

        let calling_bare = index_with_tests(
            vec![owner.clone(), hop.clone(), sibling.clone()],
            vec![with_test("parse", r#"parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_bare, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_bare),
            Some("parse"),
            "bare parse( still enters the uniqueness-stop (#7080)"
        );

        let calling_hop = index_with_tests(
            vec![owner, hop, sibling],
            vec![with_test("parse", r#"A::parse(">=1.0")"#)],
        );
        let chain = resolve_chain("op", &calling_hop, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_hop),
            Some("parse"),
            "A::parse still enters the uniqueness-stop hop"
        );
    }

    #[test]
    fn incomplete_workspace_stops_by_name() -> Result<(), String> {
        let owner = function("src/lib.rs", "helper", &[]);
        let idx = index(vec![owner]);
        let chain = resolve_chain("helper", &idx, false, &[]);
        assert!(chain.hops.is_empty());
        assert!(
            chain
                .stop_above
                .as_ref()
                .is_some_and(|edge| edge.contains("workspace-complete"))
        );
        Ok(())
    }

    #[test]
    fn recursion_stops_at_the_bound() -> Result<(), String> {
        let a = function("src/a.rs", "a", &[("b", "b()")]);
        let b = function("src/b.rs", "b", &[("a", "a()")]);
        let idx = index(vec![a, b]);
        let chain = resolve_chain("a", &idx, true, &[]);
        assert!(
            chain
                .stop_above
                .as_ref()
                .is_some_and(|edge| edge.contains("recursion"))
        );
        Ok(())
    }

    #[test]
    fn multiple_callers_stop_the_binding() -> Result<(), String> {
        let owner = function("src/lib.rs", "helper", &[]);
        let first = function("src/lib.rs", "first", &[("helper", "helper()")]);
        let second = function("src/lib.rs", "second", &[("helper", "helper()")]);
        let idx = index(vec![owner, first, second]);
        let chain = resolve_chain("helper", &idx, true, &[]);
        assert!(chain.hops.is_empty());
        assert!(
            chain
                .stop_above
                .as_ref()
                .is_some_and(|edge| edge.contains("2 callers"))
        );
        Ok(())
    }

    // #3296 review B1: a method call site (`word.validate()`) shares
    // the callee's bare name but is not callee identity — it must
    // never bind a hop.
    #[test]
    fn method_call_sites_never_bind() -> Result<(), String> {
        assert!(!is_direct_call_site("word.validate()", "validate"));
        assert!(!is_direct_call_site("internal::inner(a, b)", "inner"));
        // #3713 review (splitter-occurrence thread): the shared
        // occurrence rule looks past the shadowed `outer_inner(` prefix to
        // the direct `inner(2)` site.
        assert!(is_direct_call_site("outer_inner(inner(2))", "inner"));
        assert!(is_direct_call_site(
            "is_word_start(input, 0)",
            "is_word_start"
        ));
        assert!(is_direct_call_site("let x = helper();", "helper"));
        Ok(())
    }

    // #8633 Graphite review: the backward bracket scan in
    // `method_call_site` must fail closed, never panic or bind a
    // variable receiver to an earlier constructed argument.
    #[test]
    fn method_call_site_unmatched_opener_does_not_panic_or_bind() {
        // Reverse scan reaches the unmatched `(` of `(y` at depth 0.
        assert_eq!(method_call_site("Foo::new(1) + (y.total()", "total"), None);
        assert_eq!(method_call_site("Foo::new(1) + (y.secs()", "secs"), None);
    }

    #[test]
    fn method_call_site_variable_receiver_after_constructed_argument_does_not_bind() {
        // The actual receiver is the variable `p`; the earlier
        // `Parser::new(1)` argument must not earn Constructed credit.
        assert_eq!(
            method_call_site("check(Parser::new(1), p.total())", "total"),
            None
        );
        assert_eq!(
            method_call_site("check(Parser { n: 1 }, p.total())", "total"),
            None
        );
    }

    #[test]
    fn method_call_site_genuine_constructed_receiver_still_binds() {
        for (text, callee, ty) in [
            ("Parser::new(1).total()", "total", "Parser"),
            ("Parser { n: 1 }.total()", "total", "Parser"),
            ("Parser::new(1).secs()", "secs", "Parser"),
        ] {
            assert!(
                matches!(
                    method_call_site(text, callee),
                    Some((_, MethodReceiver::Constructed(ref found))) if found == ty
                ),
                "{text}"
            );
        }
    }

    fn one_hop_chain(caller_body: &str) -> HelperChain {
        let mut caller = function("src/lib.rs", "wrapper", &[]);
        caller.body = caller_body.to_string().into();
        HelperChain {
            hops: vec![HelperHop {
                caller,
                call_text: String::new(),
                arguments: Vec::new(),
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            }],
            stop_above: None,
        }
    }

    #[test]
    fn method_entry_checks_only_the_prefix_the_test_enters() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "pub struct Pool {}\nimpl Pool {\n    pub fn grow(&mut self) -> usize { 1 }\n}\npub fn above() {}\n#[test]\nfn enters_lower() {\n    let mut pool = Pool {};\n    assert_eq!(pool.grow(), 1);\n}\n";
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        let hop = |name, module_qualified| -> Result<HelperHop, String> {
            Ok(HelperHop {
                caller: index
                    .functions()
                    .iter()
                    .find(|item| item.name == name)
                    .ok_or_else(|| format!("missing caller {name}"))?
                    .clone(),
                call_text: String::new(),
                arguments: Vec::new(),
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            })
        };
        // Exercise the entry consumer directly: production chain selection may
        // prune an unused upper caller before this boundary is reached.
        let mut chain = HelperChain {
            hops: vec![hop("grow", false)?, hop("above", true)?],
            stop_above: None,
        };
        let test = index.tests().iter().next().ok_or("missing test")?;
        assert!(test_calls_method_entry(&index, test, &chain));
        chain.hops[0].module_qualified = true;
        assert!(!test_calls_method_entry(&index, test, &chain));
        Ok(())
    }

    // #10284 review: keyword-prefixed negation is not a macro, while a
    // user macro stays opaque with or without space before its `!`.
    #[test]
    fn opaque_macro_detection_separates_keywords_from_macro_paths() {
        for body in [
            "if !(a && b) { 1 } else { 0 }",
            "return !(flag);",
            "while !(done) {}",
            "let same = a != b;",
            "assert_eq!(a, b); write!(out, \"x\"); vec![1]",
            "let s = \"bail!(x)\"; // bail!(x)",
        ] {
            assert!(!caller_invokes_opaque_macro(body, false), "{body}");
        }
        for body in [
            "bail!(x);",
            "bail ! (x);",
            "bail !\n{ x };",
            "crate::m::bail![x];",
            // #10351 review: a bare logging name may be a crate's own
            // early-returning macro, and a path root may be a crate alias
            // (`use crate as tracing;`), so no path-qualified macro is
            // trusted.
            "info!(qty);",
            "helpers::info!(qty);",
            "tracing::info!(qty);",
            "log::warn!(qty);",
            "std::println!(\"x\");",
            // #10351 review: spacing, comments and raw identifiers do not
            // turn a qualified path into a bare trusted name.
            "dep :: println!(qty);",
            "dep::r#println!(qty);",
            "dep /* c */ :: r#println ! (qty);",
            "::println!(qty);",
            // #10351 review: a non-ASCII identifier is one token, not its
            // ASCII tail.
            "éprintln!(qty);",
            "r#éprintln!(qty);",
            "dep::éprintln!(qty);",
            // #10351 review: U+200E/U+200F are Rust whitespace, so they
            // neither cut a qualified path nor hide an invocation.
            "dep::\u{200E} println!(qty);",
            "dep\u{200F}::println!(qty);",
            "bail_at_ten!\u{200E}(qty);",
            "bail_at_ten\u{200F}!(qty);",
        ] {
            assert!(caller_invokes_opaque_macro(body, false), "{body}");
        }
        // Once any file rebinds a standard name, no bare macro is trusted.
        assert!(caller_invokes_opaque_macro("println!(\"x\");", true));
        assert!(!caller_invokes_opaque_macro("let same = a != b;", true));
        assert!(!caller_invokes_opaque_macro("r#println!(\"x\");", false));
        assert_eq!(macro_path_before("x; éprintln"), (vec!["éprintln"], false));
        assert_eq!(
            macro_path_before("x; dep    :: r#m "),
            (vec!["dep", "r#m"], false)
        );
        assert!(caller_invokes_opaque_macro("r#if!(x);", false));
        assert_eq!(macro_path_before("x; :: m"), (vec!["m"], true));
        assert_eq!(macro_path_before("let s = a"), (vec!["a"], false));
        assert_eq!(macro_path_before("(a) "), (Vec::<&str>::new(), false));
    }

    #[test]
    fn transparent_macro_scan_reuses_index_authority_and_invalidates() {
        let mut index = RustIndex::default();
        let path = PathBuf::from("src/lib.rs");
        let insert = |index: &mut RustIndex, source: &str| {
            index.insert_file_only(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    ..Default::default()
                },
            );
        };
        insert(&mut index, "pub fn safe() {}\n");
        assert!(!transparent_macro_name_rebound("safe();", &index));
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        for _ in 0..8 {
            assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        }
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        let cloned = index.clone();
        assert!(!transparent_macro_name_rebound(
            "println!(\"ok\");",
            &cloned
        ));
        assert_eq!(
            cloned
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        insert(&mut index, "macro_rules! println { ($($t:tt)*) => {} }\n");
        assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        let file = index.file_data_mut(&path);
        assert!(file.is_some());
        if let Some(file) = file {
            file.source = "pub fn safe() {}\n".into();
        }
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            2
        );
        insert(&mut index, "use foreign::*;\n");
        assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
        assert_eq!(
            transparent_macro_name_rebound_uncached(&index),
            transparent_macro_name_rebound("println!(\"ok\");", &index)
        );
        let before_scope = index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed);
        index.macro_owned_crates.insert("foreign".to_string());
        assert_eq!(
            transparent_macro_name_rebound_uncached(&index),
            transparent_macro_name_rebound("println!(\"ok\");", &index)
        );
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            before_scope + 1
        );
        let before_manifest = index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed);
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::default();
        assert_eq!(
            transparent_macro_name_rebound_uncached(&index),
            transparent_macro_name_rebound("println!(\"ok\");", &index)
        );
        assert_eq!(
            index
                .call_identity_memos
                .transparent_macro_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            before_manifest + 1
        );
    }

    #[test]
    fn transparent_macro_scan_concurrent_calls_preserve_uncached_answer() -> Result<(), String> {
        let mut index = RustIndex::default();
        let path = PathBuf::from("src/lib.rs");
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path,
                source: "macro_rules! println { ($($t:tt)*) => {} }\n".into(),
                ..Default::default()
            },
        );
        std::thread::scope(|scope| -> Result<(), String> {
            let mut handles = Vec::new();
            for _ in 0..8 {
                let index = &index;
                handles.push(scope.spawn(move || {
                    assert!(transparent_macro_name_rebound("println!(\"ok\");", index));
                }));
            }
            for handle in handles {
                handle
                    .join()
                    .map_err(|error| format!("macro scan worker panicked: {error:?}"))?;
            }
            Ok(())
        })?;
        assert!(transparent_macro_name_rebound_uncached(&index));
        let scans = index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!((1..=8).contains(&scans));
        Ok(())
    }

    #[test]
    fn transparent_macro_scan_respects_replaced_and_poisoned_manifest_authority()
    -> Result<(), String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-transparent-macro-manifest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let manifest = root.join("Cargo.toml");
        let plain = "[package]\nname='demo'\nversion='0.0.0'\n";
        let shadow = "[package]\nname='demo'\nversion='0.0.0'\n[dependencies]\nstd='1'\n";
        std::fs::write(&manifest, plain).map_err(|error| error.to_string())?;
        let mut index = RustIndex::default();
        let path = PathBuf::from("src/lib.rs");
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path,
                source: "use std::prelude::v1::*;\n".into(),
                ..Default::default()
            },
        );
        assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        index.drop_in_manifests.poison_verdict_cache_for_test();
        std::fs::write(&manifest, shadow).map_err(|error| error.to_string())?;
        assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
        assert_eq!(
            transparent_macro_name_rebound_uncached(&index),
            transparent_macro_name_rebound("println!(\"ok\");", &index)
        );
        std::fs::write(&manifest, plain).map_err(|error| error.to_string())?;
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn transparent_macro_scan_waits_for_concurrent_verifier_poison() -> Result<(), String> {
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::Duration;
        let root = std::env::temp_dir().join(format!(
            "ripr-transparent-concurrent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let manifest = root.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname='demo'\nversion='0.0.0'\n")
            .map_err(|error| error.to_string())?;
        let mut index = RustIndex::default();
        let path = PathBuf::from("src/lib.rs");
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path,
                source: "use std::prelude::v1::*;\n".into(),
                ..Default::default()
            },
        );
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
        std::thread::scope(|scope| -> Result<(), String> {
            let (locked_tx, locked_rx) = mpsc::sync_channel(0);
            let (release_tx, release_rx) = mpsc::sync_channel(0);
            let authority = index.drop_in_manifests.clone();
            let poisoner = scope.spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    authority.hold_and_poison_standard_root_for_test(locked_tx, release_rx);
                }));
            });
            locked_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|error| error.to_string())?;
            let (attempt_tx, attempt_rx) = mpsc::sync_channel(0);
            if !index
                .drop_in_manifests
                .notify_before_standard_lock_for_test(attempt_tx)
            {
                let _ = release_tx.send(());
                return Err("could not arm verifier lock hook".to_string());
            }
            let (result_tx, result_rx) = mpsc::sync_channel(1);
            let reader_index = &index;
            let reader = scope.spawn(move || {
                let _ = result_tx.send(transparent_macro_name_rebound(
                    "println!(\"ok\");",
                    reader_index,
                ));
            });
            if let Err(error) = attempt_rx.recv_timeout(Duration::from_secs(5)) {
                let _ = release_tx.send(());
                return Err(error.to_string());
            }
            let early = result_rx.recv_timeout(Duration::from_millis(100));
            let blocked = matches!(early, Err(RecvTimeoutError::Timeout));
            let write_result = std::fs::write(
                &manifest,
                "[package]\nname='demo'\nversion='0.0.0'\n[dependencies]\nstd='1'\n",
            );
            let release_result = release_tx.send(());
            write_result.map_err(|error| error.to_string())?;
            release_result.map_err(|error| error.to_string())?;
            let result = match early {
                Ok(value) => value,
                Err(RecvTimeoutError::Timeout) => result_rx
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(|error| error.to_string())?,
                Err(error) => return Err(error.to_string()),
            };
            poisoner
                .join()
                .map_err(|error| format!("manifest poisoner panicked: {error:?}"))?;
            reader
                .join()
                .map_err(|error| format!("manifest reader panicked: {error:?}"))?;
            assert!(
                blocked,
                "cached lookup returned while verifier lock was held"
            );
            assert!(
                result,
                "poisoned verifier must recompute the changed manifest verdict"
            );
            Ok(())
        })?;
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }

    // #10357 item 3: literal/bool std macros (`cfg!`, `line!`, …) expand with
    // no `return`, but were missing from the transparent allowlist.
    #[test]
    fn transparent_std_macros_include_cfg_and_line_literals() -> Result<(), String> {
        use crate::analysis::facts::OwnedRustIndex;
        for body in [
            "let _d = cfg!(debug_assertions); if is_bulk(qty) { 5 } else { 0 }",
            "let _here = line!(); if is_bulk(qty) { 5 } else { 0 }",
            "file!(); column!(); module_path!(); if is_bulk(qty) { 5 } else { 0 }",
            "let _n = env!(\"CARGO_PKG_NAME\"); if is_bulk(qty) { 5 } else { 0 }",
            "let _x = option_env!(\"X\"); if is_bulk(qty) { 5 } else { 0 }",
            "let _t = include_str!(\"t.txt\"); if is_bulk(qty) { 5 } else { 0 }",
            "let _b = include_bytes!(\"b.bin\"); if is_bulk(qty) { 5 } else { 0 }",
        ] {
            assert!(
                !caller_invokes_opaque_macro(body, false),
                "expected transparent: {body}"
            );
        }
        for body in [
            "std::env!(\"X\"); if is_bulk(qty) { 5 } else { 0 }",
            "core::cfg!(debug_assertions); if is_bulk(qty) { 5 } else { 0 }",
            "std::line!(); if is_bulk(qty) { 5 } else { 0 }",
            "std::include_str!(\"t.txt\"); if is_bulk(qty) { 5 } else { 0 }",
        ] {
            assert!(
                caller_invokes_opaque_macro(body, false),
                "expected opaque: {body}"
            );
        }
        let path = PathBuf::from("src/lib.rs");
        let source = "macro_rules! cfg { () => { true }; }\npub fn w(qty: u32) -> u32 { cfg!(); if qty > 1 { 5 } else { 0 } }\n";
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let index = RustIndex::from_owned(OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        if !transparent_macro_name_rebound("cfg!();", &index) {
            return Err(
                "stop condition: rebinding scan must detect local macro_rules! cfg (#10357)"
                    .to_string(),
            );
        }
        assert!(
            caller_invokes_opaque_macro("cfg!(); if is_bulk(qty) { 5 } else { 0 }", true),
            "rebound cfg must stay opaque"
        );
        Ok(())
    }

    /// #16388 item 2: a body-scoped name joins the rebinding scan only when
    /// the caller invokes it bare, in any spelling. The word in a string, a
    /// comment or a longer name leaves a local `anyhow` definition unread.
    #[test]
    fn a_body_scoped_name_joins_the_scan_only_when_invoked_bare() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "macro_rules! anyhow { ($($t:tt)*) => { 0 }; }\npub fn w(qty: u32) -> u32 { if qty > 1 { 5 } else { 0 } }\n";
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        for body in [
            "let _ = anyhow!(\"qty {qty}\");",
            "let _ = anyhow ! (qty);",
            "let _ = r#anyhow!(qty);",
            "println!(\"{}\", anyhow!(qty));",
        ] {
            assert!(transparent_macro_name_rebound(body, &index), "{body}");
        }
        for body in [
            "println!(\"anyhow error {qty}\");",
            "// anyhow!(qty)\nprintln!(\"{qty}\");",
            "let anyhow_count = 1; println!(\"{anyhow_count}\");",
            "let _ = my_anyhow!(qty);",
        ] {
            assert!(!transparent_macro_name_rebound(body, &index), "{body}");
        }
        Ok(())
    }

    // #6694 / #6672: an exact oracle on the wrapper's result stands for the
    // helper's result only when the wrapper hands that result to its return.
    #[test]
    fn chain_forwards_owner_result_accepts_tail_call_and_if_condition() {
        for body in [
            "pub fn capped_score(value: u32) -> u32 {\n    capped(value, 10)\n}",
            "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) {\n        5\n    } else {\n        0\n    }\n}",
            "pub fn order_discount(qty: u32) -> u32 {\n    // a comment; with a semicolon\n    if !is_bulk(qty) { 0 } else { 5 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    let _unused = 3;\n    capped(qty, 10)\n}",
            // #10284 controls: unshadowed bare standard macros expand to no
            // `return` of their own, and a `!=` is not a macro.
            "pub fn w(qty: u32) -> u32 {\n    println!(\"{qty}\");\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    debug_assert!(qty != 0);\n    if !is_bulk(qty) { 0 } else { 5 }\n}",
            // Controls for the value comparison: distinct values forward.
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 05 } else { 6 }\n}",
            "pub fn w(qty: u32) -> &str {\n    if is_bulk(qty) { \"b\" } else { \"a\" }\n}",
        ] {
            let callee = if body.contains("is_bulk") {
                "is_bulk"
            } else {
                "capped"
            };
            assert!(
                chain_forwards_owner_result(callee, &one_hop_chain(body)),
                "{body}"
            );
        }
    }

    #[test]
    fn chain_forwards_owner_result_refuses_shapes_that_drop_or_transform_the_result() {
        for body in [
            // discarded result
            "pub fn w(qty: u32) -> u32 {\n    let _ = is_bulk(qty);\n    5\n}",
            "pub fn w(qty: u32) -> u32 {\n    is_bulk(qty);\n    5\n}",
            // let-bound result (not followed in V1)
            "pub fn w(qty: u32) -> u32 {\n    let bulk = is_bulk(qty);\n    if bulk { 5 } else { 0 }\n}",
            // the call sits in one branch, behind another condition
            "pub fn w(qty: u32) -> bool {\n    if qty == 10 { true } else { is_bulk(qty) }\n}",
            // equal branches never reveal the helper's result
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 5 }\n}",
            // #6780 review round 2: equal by value, distinct by text
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 05 } else { 5 }\n}",
            "pub fn w(qty: u32) -> &str {\n    if is_bulk(qty) { \"\\x61\" } else { \"a\" }\n}",
            // compound condition
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) && qty > 99 { 5 } else { 0 }\n}",
            // else-if chain
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else if qty > 3 { 1 } else { 0 }\n}",
            // arithmetic on the result
            "pub fn w(qty: u32) -> bool {\n    is_bulk(qty) || true\n}",
            // early exit before the tail
            "pub fn w(qty: u32) -> bool {\n    if qty == 10 { return true; }\n    is_bulk(qty)\n}",
            "pub fn w(qty: u32) -> Option<bool> {\n    let q = Some(qty)?;\n    Some(is_bulk(q))\n}",
            // method call with the same name is not the hop
            "pub fn w(qty: u32) -> bool {\n    self.is_bulk(qty)\n}",
            // #10284: a local binding shadows the callee
            "pub fn w(qty: u32) -> u32 {\n    let is_bulk = |_q: u32| true;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            // #10284: a user macro may hide an early `return`
            "pub fn w(qty: u32) -> u32 {\n    bail_at_ten!(qty);\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    crate::bail![qty];\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    bail_at_ten ! (qty);\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        ] {
            assert!(
                !chain_forwards_owner_result("is_bulk", &one_hop_chain(body)),
                "{body}"
            );
        }
        assert!(!chain_forwards_owner_result(
            "is_bulk",
            &HelperChain {
                hops: Vec::new(),
                stop_above: None,
            }
        ));
    }

    // #6780 review B1 / B3: rebinding the forwarded parameter or a computed
    // branch value refuses forwarding.
    #[test]
    fn chain_forwards_owner_result_refuses_rebinding_and_computed_branches() {
        let chain_with_args = |body: &str| {
            let mut chain = one_hop_chain(body);
            if let Some(hop) = chain.hops.first_mut() {
                hop.arguments = vec!["qty".to_string()];
            }
            chain
        };
        assert!(chain_forwards_owner_result(
            "is_bulk",
            &chain_with_args(
                "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 0 }\n}"
            )
        ));
        assert!(chain_forwards_owner_result(
            "is_bulk",
            &chain_with_args(
                "pub fn w(qty: u32) -> u32 {\n    use std::collections::HashMap;\n    if is_bulk(qty) { 5 } else { 0 }\n}"
            )
        ));
        for body in [
            "pub fn w(qty: u32) -> u32 {\n    let qty = qty * 2;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(mut qty: u32) -> u32 {\n    qty = qty + 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(mut qty: u32) -> u32 {\n    qty <<= 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { qty / 2 } else { 5 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { FIVE } else { 0 }\n}",
            // #10357 item 2: non-`let` callee shadowing inside the wrapper.
            "pub fn w(qty: u32) -> u32 {\n    fn is_bulk(_: u32) -> bool { true }\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    static is_bulk: fn(u32) -> bool = |_| true;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
            "pub fn w(qty: u32) -> u32 {\n    use other::is_bulk;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        ] {
            assert!(
                !chain_forwards_owner_result("is_bulk", &chain_with_args(body)),
                "{body}"
            );
        }
    }

    // #16420: a bare logging macro is transparent only on the hop path,
    // with no rebinding, and with the callee outside its arguments.
    #[test]
    fn a_bare_logging_macro_needs_the_hop_check_and_clean_arguments() {
        let opaque = |body: &str, rebound: bool| {
            macro_invocation_is_unestablished(
                body,
                rebound,
                TRANSPARENT_STD_MACROS,
                Some((&[], "is_bulk")),
            )
        };
        assert!(!opaque("info!(\"order {qty}\"); is_bulk(qty)", false));
        assert!(!opaque("r#warn!(qty, \"order\"); is_bulk(qty)", false));
        assert!(opaque("info!(\"bulk {}\", is_bulk(qty));", false));
        assert!(opaque("error!(\"order\"); is_bulk(qty)", true));
        assert!(caller_invokes_opaque_macro("info!(\"order\");", false));
        assert!(invokes_bare_macro("info ! (\"order\")", "info"));
        assert!(invokes_bare_macro("r#info!(\"order\")", "info"));
        assert!(!invokes_bare_macro("tracing::info!(\"order\")", "info"));
        assert!(!invokes_bare_macro("let e = \"info!(x)\";", "info"));
        assert!(!invokes_bare_macro(
            "information!(x); let info = 1;",
            "info"
        ));
    }

    #[test]
    fn caller_rebinds_parameter_finds_patterns_and_assignments() {
        for body in [
            "fn w(qty: u32) -> u32 { let qty = 2; qty }",
            "fn w(qty: u32) -> u32 { let (a, qty) = (1, 2); qty }",
            "fn w(mut qty: u32) -> u32 { qty -= 1; qty }",
            "fn w(qty: u32) -> u32 { for qty in 0..3 {} 1 }",
            "fn w(qty: Option<u32>) -> u32 { match qty { Some(qty) => qty, None => 0 } }",
            "fn w(qty: u32) -> u32 { [1].iter().map(|qty| qty + 1).sum() }",
            "fn w(qty: u32) -> u32 { match qty { n @ 1..=3 => n, qty @ _ => qty } }",
            // A guarded arm whose pattern binds the parameter still rebinds.
            "fn w(qty: Option<u32>) -> u32 { match qty { Some(qty) if qty > 3 => qty, _ => 0 } }",
            "fn w(qty: Line) -> u32 { match qty { Line { qty } => qty } }",
            "fn w(qty: u32, n: Line) -> u32 { match n { Line { qty, .. } if qty > 1 => qty, _ => 0 } }",
            // #6780 review round 2: a comma-less block arm before the
            // binding arm must not hide `Some(qty)`.
            "fn w(qty: Option<u32>, f: bool) -> bool { match qty { None => if f { 1 } else { 2 } Some(qty) => is_bulk(qty) } }",
            // #16406 review: a pattern macro may bind the parameter, and a
            // macro whose tokens hold an arm stays on the lexical scan.
            "fn w(qty: u32) -> bool { match Some(qty + 1) { bind!(qty) => is_bulk(qty), None => false } }",
            "fn w(qty: u32) -> u32 { let _t = arms! { 0 => {\n qty + 1\n }\n Some(qty) => 0 }; 1 }",
        ] {
            assert!(caller_rebinds_parameter(body, "qty"), "{body}");
        }
        // #16406 review: a raw-identifier parameter spelled `r#qty` in the
        // signature is rebound by an arm pattern spelled `r#qty`.
        let raw = "fn w(r#qty: u32) -> bool { match Some(r#qty + 1) { Some(r#qty) => is_bulk(r#qty), None => false } }";
        assert!(caller_rebinds_parameter(raw, "r#qty"), "{raw}");
        assert!(match_arm_patterns_bind(raw, "r#qty") == Some(true), "{raw}");
        for body in [
            "fn w(qty: u32) -> u32 { if is_bulk(qty) { 5 } else { 0 } }",
            "fn w(qty: u32) -> bool { qty <= 3 || qty == 9 || qty >= 7 }",
            "fn w(qty: u32) -> u32 { let other = qty + 1; other }",
            // CodeRabbit (#6780): a match guard only reads the parameter.
            "fn w(qty: u32, n: u32) -> u32 { match n { n if n > qty => 1, _ => 0 } }",
            "fn w(qty: u32, n: u32) -> u32 { match n { 0 => 0, m if is_bulk(qty) => m, _ => 1 } }",
            // A guard-like word inside the pattern is not a guard.
            "fn w(qty: u32, n: Diff) -> u32 { match n { Diff { iff } if iff > qty => 1, _ => 0 } }",
            // #6780 review round 3: a comma-less block arm (rustfmt's
            // layout) that never names the parameter is not a rebinding.
            "fn w(qty: u32, n: Option<u32>, f: bool) -> u32 { let k = is_bulk(qty); match n { None => {\n if f { 1 } else { 2 }\n }\n Some(m) => m, } }",
            // #10357 item 4: a comma-less block arm that only reads the
            // parameter does not rebind it for the arms after it.
            "fn w(qty: u32, n: u32) -> u32 { let _t = match n { 0 => {\n qty + 1\n }\n _ => 0, }; if is_bulk(qty) { 5 } else { 0 } }",
            // #16406 review: an arrow inside a log string is not an arm.
            "fn w(qty: u32, n: u32) -> u32 { println!(\"qty => {qty}\"); let _t = match n { 0 => {\n qty + 1\n }\n _ => 0, }; if is_bulk(qty) { 5 } else { 0 } }",
        ] {
            assert!(!caller_rebinds_parameter(body, "qty"), "{body}");
        }
    }

    // #6780 round 5: the lexical fallback path of `test_call_is_shadowed`
    // (the test's file is absent from the index, so no parser facts exist).
    #[test]
    fn test_call_is_shadowed_on_the_lexical_fallback_path() {
        let wrapper = function("src/lib.rs", "order_discount", &[]);
        let idx = index(vec![wrapper.clone()]);
        let mut test = test_summary_calling("order_discount", "order_discount(10)");
        test.start_line = 10;
        test.end_line = 14;
        assert!(test.nested_fn_names.is_empty() && test.let_bindings.is_empty());
        test.body = "{\n    assert_eq!(order_discount(9), 0);\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
        assert!(idx.files().get(&test.file).is_none(), "fallback path only");
        // The binding on body line 2 shadows the call on line 3, not line 1.
        assert!(test_call_is_shadowed(&idx, &test, "order_discount", 13));
        assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
        // A hoisted nested fn shadows every line.
        test.body = "{\n    assert_eq!(order_discount(10), 5);\n    fn order_discount(_: u32) -> u32 { 5 }\n}"
            .into();
        assert!(test_call_is_shadowed(&idx, &test, "order_discount", 11));
        // A renamed import shadows; a plain body does not.
        test.body = "{\n    use crate::other::fake as order_discount;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
        assert!(test_call_is_shadowed(&idx, &test, "order_discount", 12));
        test.body = "{\n    assert_eq!(order_discount(10), 5);\n}".into();
        assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
        // A second workspace function of the same name: not unique.
        let mut twin = wrapper;
        twin.file = PathBuf::from("src/tests.rs");
        let twins = index(vec![function("src/lib.rs", "order_discount", &[]), twin]);
        assert!(test_call_is_shadowed(&twins, &test, "order_discount", 11));
    }

    // #7985: the shared import gate also treats a macro that may define the
    // callee's name as a shadow, on the helper-hop path too.
    #[test]
    fn test_call_is_shadowed_by_a_macro_defined_same_named_fn() {
        let wrapper = function("src/lib.rs", "order_discount", &[]);
        let idx = index(vec![wrapper]);
        let mut test = test_summary_calling("order_discount", "order_discount(10)");
        test.start_line = 10;
        test.end_line = 14;
        // The macro names the fn through its `$n:ident` binder, so neither
        // `fn order_discount` nor a `let` appears in the body: only the
        // macro rule can shadow the call, not the lexical body scan.
        let shadow = "macro_rules! make {\n    ($n:ident) => { fn $n(_: u32) -> u32 { 5 } };\n}\nmake!(order_discount);\n";
        let tail = "fn t() {\n    assert_eq!(order_discount(10), 5);\n}";
        test.body = format!("{shadow}{tail}").into();
        assert!(idx.files().get(&test.file).is_none(), "fallback path only");
        assert!(test_call_is_shadowed(&idx, &test, "order_discount", 11));
        // Control: the same macro defining another name leaves the call
        // unshadowed through the same entry point.
        test.body = format!(
            "{}{tail}",
            shadow.replace("make!(order_discount)", "make!(other_name)")
        )
        .into();
        assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
    }

    // #7088: memoized uniqueness and import defeat must match the direct
    // checks and stay stable across call lines on the same test/callee.
    #[test]
    fn test_call_is_shadowed_memo_matches_uncached_uniqueness_and_import() {
        let wrapper = function("src/lib.rs", "order_discount", &[]);
        let idx = index(vec![wrapper.clone()]);
        let mut test = test_summary_calling("order_discount", "order_discount(10)");
        test.start_line = 10;
        test.body = "{\n    assert_eq!(order_discount(9), 0);\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
        let uncached = |line: usize| {
            let source = test.body.as_str();
            let import_defeat = {
                let renamed_import = crate::analysis::classify::reveal::flattened_use_paths(source)
                    .iter()
                    .any(|import| {
                        import.alias.as_deref() == Some("order_discount")
                            && import.path.rsplit("::").next() != Some("order_discount")
                    });
                renamed_import
                    || crate::analysis::classify::reveal::file_imports_foreign_callee_name(
                        source,
                        "order_discount",
                        &idx.package_names,
                    )
            };
            !callee_is_unique("order_discount", &idx)
                || import_defeat
                || test_body_shadows_name(&idx, &test, "order_discount", line)
        };
        let _scope = crate::analysis::syntax::run_memo::enter();
        for line in [11_usize, 13] {
            assert_eq!(
                test_call_is_shadowed(&idx, &test, "order_discount", line),
                uncached(line)
            );
        }
        let mut twin = wrapper;
        twin.file = PathBuf::from("src/tests.rs");
        let twins = index(vec![function("src/lib.rs", "order_discount", &[]), twin]);
        assert!(test_call_is_shadowed(&twins, &test, "order_discount", 11));
        assert!(!callee_is_unique("order_discount", &twins));
    }

    // #7088 review: a memo scope must not outlive a membership change of the
    // index it answered for.
    #[test]
    fn callee_is_unique_cached_tracks_membership_changes_within_a_scope() {
        let mut idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
        let _scope = crate::analysis::syntax::run_memo::enter();
        assert!(callee_is_unique_cached("order_discount", &idx));
        idx.push_function(function("src/tests.rs", "order_discount", &[]));
        assert!(!callee_is_unique("order_discount", &idx));
        assert!(
            !callee_is_unique_cached("order_discount", &idx),
            "a same-named function pushed after the first answer makes the callee ambiguous"
        );
    }

    // #7088 review: an imported (renamed) callee must stay defeated through
    // the memo, not only the no-import case.
    #[test]
    fn test_call_is_shadowed_memo_keeps_a_renamed_import_defeated() {
        let idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
        let mut test = test_summary_calling("order_discount", "order_discount(10)");
        test.body =
            "use other::compute as order_discount;\nfn t() {\n    order_discount(10);\n}\n".into();
        let _scope = crate::analysis::syntax::run_memo::enter();
        for line in [2_usize, 3] {
            assert!(
                test_call_is_shadowed(&idx, &test, "order_discount", line),
                "renamed import defeats the call on line {line}"
            );
        }
    }

    // #7088: import defeat and uniqueness are call-line-independent; only the
    // body shadow check varies by line.
    #[test]
    fn test_call_is_shadowed_reuses_import_and_uniqueness_across_call_lines() {
        let source = concat!(
            "macro_rules! unused { () => {}; }\n",
            "fn t() {\n    order_discount(1);\n    order_discount(2);\n}\n",
        );
        let idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
        let mut test = test_summary_calling("order_discount", "order_discount(1)");
        test.body = source.into();
        assert!(idx.files().get(&test.file).is_none(), "fallback path only");
        let scans = || super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
        let _scope = crate::analysis::syntax::run_memo::enter();
        super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
        // The import answer is call-line independent: the first ask pays the
        // scan, every later ask (here through the shadow check, per call
        // line) reads the memo.
        let imported = source_imports_foreign_entry(&idx, source, "order_discount");
        assert!(!imported);
        assert!(scans() >= 1, "the first import ask scans the source");
        assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 4));
        assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 5));
        let after_calls = scans();
        assert!(!source_imports_foreign_entry(
            &idx,
            source,
            "order_discount"
        ));
        assert_eq!(
            scans(),
            after_calls,
            "a repeated import ask reuses the memoized answer"
        );
        for _ in 0..3 {
            assert!(callee_is_unique_cached("order_discount", &idx));
        }
    }

    // #6780 review round 3: the abstention applies only when every
    // owner-reaching relation is the chain; one direct owner call lifts it.
    #[test]
    fn helper_only_reach_requires_chain_relations_without_a_direct_call() {
        let helper = test_summary_calling("entry", "entry(10)");
        let direct = test_summary_calling("is_bulk", "is_bulk(10)");
        let near = test_summary_calling("other", "other(1)");
        assert!(helper_only_reach(&[(
            &helper,
            RelationReason::HelperOwnerCall
        )]));
        assert!(helper_only_reach(&[
            (&helper, RelationReason::HelperOwnerCall),
            (&near, RelationReason::SameTestFile),
        ]));
        assert!(!helper_only_reach(&[
            (&helper, RelationReason::HelperOwnerCall),
            (&direct, RelationReason::DirectOwnerCall),
        ]));
        assert!(!helper_only_reach(&[
            (&direct, RelationReason::DirectOwnerCall),
            (&helper, RelationReason::HelperOwnerCall),
        ]));
        assert!(!helper_only_reach(&[(
            &direct,
            RelationReason::DirectOwnerCall
        )]));
        assert!(!helper_only_reach(&[(&near, RelationReason::SameTestFile)]));
        assert!(!helper_only_reach(&[]));
    }

    /// #11248: the carried value must reach the result unmerged.
    #[test]
    fn carried_value_must_stay_injective() {
        let ok = |body: &str| carried_value_stays_injective(body, "base");
        assert!(ok("fn f() -> String {\n    format!(\"{}\", base())\n}"));
        assert!(ok("fn f() -> String {\n    base().to_string()\n}"));
        assert!(ok(
            "fn f(x: &str) -> String {\n    format!(\"{}{}\", &x, base())\n}"
        ));
        // A bitwise and collapses the value; so does nesting the callee.
        assert!(!ok(
            "fn f() -> String {\n    format!(\"{}\", base() & 1)\n}"
        ));
        assert!(!ok(
            "fn f(mask: u32) -> String {\n    format!(\"{}\", base() & mask)\n}"
        ));
        assert!(!ok("fn f() -> String {\n    base(base(1)).to_string()\n}"));
        // A parameter named like a method is not that method.
        assert!(!ok(
            "fn f(len: usize) -> String {\n    format!(\"{}{}\", len, base().len())\n}"
        ));
    }

    /// #11248: only a plain `{}` placeholder keeps the whole interpolated value.
    #[test]
    fn format_data_forwarding_needs_plain_placeholders() {
        let body = |literal: &str| {
            format!("fn banner() -> String {{\n    format!({literal}, title())\n}}")
        };
        assert!(format_placeholders_are_plain(&body("\"[{}]\"")));
        assert!(format_placeholders_are_plain(&body("\"{{}} {}\"")));
        for spec in [
            "\"{:.1}\"",
            "\"{:?}\"",
            "\"{:>5}\"",
            "\"{:x}\"",
            "\"{0}\"",
            "\"{name}\"",
        ] {
            assert!(!format_placeholders_are_plain(&body(spec)), "{spec}");
        }
    }

    #[test]
    fn chain_forwards_owner_result_checks_every_hop() {
        let mut lower = function("src/lib.rs", "middle", &[]);
        lower.body = "fn middle(qty: u32) -> bool {\n    is_bulk(qty)\n}"
            .to_string()
            .into();
        let mut upper = function("src/lib.rs", "entry", &[]);
        upper.body = "pub fn entry(qty: u32) -> u32 {\n    if middle(qty) { 5 } else { 0 }\n}"
            .to_string()
            .into();
        let hop = |caller: FunctionSummary| HelperHop {
            caller,
            call_text: String::new(),
            arguments: Vec::new(),
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        };
        let chain = HelperChain {
            hops: vec![hop(lower.clone()), hop(upper)],
            stop_above: None,
        };
        assert!(chain_forwards_owner_result("is_bulk", &chain));
        let mut dropping = function("src/lib.rs", "entry", &[]);
        dropping.body = "pub fn entry(qty: u32) -> u32 {\n    let _ = middle(qty);\n    5\n}"
            .to_string()
            .into();
        let chain = HelperChain {
            hops: vec![hop(lower), hop(dropping)],
            stop_above: None,
        };
        assert!(!chain_forwards_owner_result("is_bulk", &chain));
        // #6780 review: a test calling only `middle` observes `middle`'s
        // forwarded result, so the dropping `entry` above it does not
        // matter; a test calling `entry` (alone or beside one calling
        // `middle`) still bounds the check at `entry`.
        fn related<'a>(
            tests: &[&'a crate::analysis::facts::TestSummary],
        ) -> Vec<(&'a crate::analysis::facts::TestSummary, RelationReason)> {
            tests
                .iter()
                .map(|test| (*test, RelationReason::HelperOwnerCall))
                .collect()
        }
        let calling = |name: &str, text: &str| {
            let mut test = test_summary_calling(name, text);
            test.name = format!("calls_{name}");
            test
        };
        let middle_test = calling("middle", "assert!(middle(10));");
        let entry_test = calling("entry", "assert_eq!(entry(10), 5);");
        let empty = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex::default());
        assert!(chain_forwards_to_observed_hops(
            "is_bulk",
            &chain,
            &related(&[&middle_test]),
            &empty
        ));
        assert!(!chain_forwards_to_observed_hops(
            "is_bulk",
            &chain,
            &related(&[&entry_test]),
            &empty
        ));
        assert!(!chain_forwards_to_observed_hops(
            "is_bulk",
            &chain,
            &related(&[&middle_test, &entry_test]),
            &empty
        ));
        // A helper-owner-call test whose hop cannot be found checks the
        // whole chain.
        let unknown = calling("other", "assert!(other(10));");
        assert!(!chain_forwards_to_observed_hops(
            "is_bulk",
            &chain,
            &related(&[&middle_test, &unknown]),
            &empty
        ));
    }

    // #8633 review: a method hop's tail forwards only on the receiver
    // the site binding admits. A tail call on a different owner must
    // not inherit the bound `self.` hop's credit.
    #[test]
    fn method_tail_forwarding_binds_to_the_recorded_receiver() {
        let method_chain = |body: &str, call_text: &str| {
            let mut caller = function("src/lib.rs", "total", &[("secs", call_text)]);
            caller.impl_context = FunctionImplContext::Impl {
                self_type: "Parser".to_string(),
            };
            caller.body = body.to_string().into();
            HelperChain {
                hops: vec![HelperHop {
                    caller,
                    call_text: call_text.to_string(),
                    arguments: Vec::new(),
                    receiver: None,
                    through_macro: false,
                    multi_site: false,
                    module_qualified: false,
                    crate_qualifier: None,
                    transparent_macros_rebound: false,
                    verified_macro_roots: Vec::new(),
                    diverging_handlers: Vec::new(),
                }],
                stop_above: None,
            }
        };
        // Same owner through `self`, and through a constructed value of
        // the same type, forwards.
        for body in [
            "fn total(&self) -> u64 {\n    self.secs()\n}",
            "fn total(&self) -> u64 {\n    Parser { n: 1 }.secs()\n}",
        ] {
            assert!(
                chain_forwards_owner_result("secs", &method_chain(body, "self.secs()")),
                "{body}"
            );
        }
        // A different constructed owner in the tail does not forward.
        assert!(!chain_forwards_owner_result(
            "secs",
            &method_chain(
                "fn total(&self) -> u64 {\n    let _bound = self.secs();\n    Other { n: 1 }.secs()\n}",
                "self.secs()"
            )
        ));
    }

    // #3296 review B2: only whole-token literals bind; an identifier
    // like `a2` is never the literal `2`.
    #[test]
    fn strict_literals_reject_identifiers() -> Result<(), String> {
        assert_eq!(strict_literal("\"ab\"").as_deref(), Some("\"ab\""));
        assert_eq!(strict_literal("'x'").as_deref(), Some("'x'"));
        assert_eq!(strict_literal("42").as_deref(), Some("42"));
        assert_eq!(strict_literal("true").as_deref(), Some("true"));
        assert_eq!(strict_literal("a2"), None);
        assert_eq!(strict_literal("input"), None);
        assert_eq!(strict_literal("input.trim()"), None);
        Ok(())
    }

    #[test]
    fn test_reaches_through_the_entry_hop() -> Result<(), String> {
        let owner = function("src/lib.rs", "is_word_start", &[]);
        let caller = function(
            "src/lib.rs",
            "classify",
            &[("is_word_start", "is_word_start(input, 0)")],
        );
        let idx = index(vec![owner.clone(), caller]);
        let test_calls = vec![CallFact {
            line: 1,
            name: "classify".to_string(),
            text: "classify(\" x\")".to_string().into(),
        }];
        assert!(test_reaches_through_chain(&test_calls, "is_word_start", &idx, true).is_some());
        let unrelated = vec![CallFact {
            line: 1,
            name: "other".to_string(),
            text: "other()".to_string().into(),
        }];
        assert!(test_reaches_through_chain(&unrelated, "is_word_start", &idx, true).is_none());
        Ok(())
    }

    #[test]
    fn helper_return_value_evaluates_identity_tails_and_fails_closed_otherwise()
    -> Result<(), String> {
        let mut inputs = super::super::value_transfer::ExactInputs::new();
        inputs.insert("input".to_string(), "\" x\"".to_string());
        // An identity closure evaluates through the #3295 families.
        let evaluated = FunctionSummary {
            body: "pub fn first_char(input: &str) -> char {
    let prev = input.chars().next().map_or('?', |c| c);
    prev
}
"
            .into(),
            start_line: 1,
            ..function("src/lib.rs", "first_char", &[])
        };
        let empty = RustIndex::default();
        let eval = HelperEval::root(&empty, true);
        match helper_return_value(&evaluated, &inputs, &eval) {
            Some(value) => assert_eq!(value.render(), "' '"),
            None => return Err("expected the identity tail to evaluate".to_string()),
        }
        // A non-identity closure is an unsupported edge: the return
        // fails closed instead of guessing a boolean.
        let closed = FunctionSummary {
            body: "pub fn is_word_start(input: &str) -> bool {
    let prev = input.chars().next().map_or(true, |c| c == ' ');
    prev
}
"
            .into(),
            start_line: 1,
            ..function("src/lib.rs", "is_word_start", &[])
        };
        assert!(helper_return_value(&closed, &inputs, &eval).is_none());
        Ok(())
    }

    #[test]
    fn shadowed_first_occurrence_still_resolves_direct_site() -> Result<(), String> {
        // #3713 review: the matcher and the splitter share one
        // occurrence-resolution rule, so a shadowed first occurrence no
        // longer hides a direct call later on the same line.
        if !is_direct_call_site("my_inner(2); inner(1)", "inner") {
            return Err("expected the second occurrence to qualify".to_string());
        }
        match split_call_arguments_text("my_inner(2); inner(1)", "inner") {
            Some(arguments) if arguments == vec!["1".to_string()] => Ok(()),
            other => Err(format!("expected [\"1\"], got {other:?}")),
        }
    }

    #[test]
    fn non_ascii_callee_after_shadowed_occurrence_does_not_panic() -> Result<(), String> {
        // A shadowed first occurrence of a callee whose name starts with a
        // multibyte char must advance by that char's width, not one byte.
        if is_direct_call_site("my_заказ(2);", "заказ") {
            return Err("a prefixed occurrence must not qualify".to_string());
        }
        match split_call_arguments_text("my_заказ(2); заказ(1)", "заказ") {
            Some(arguments) if arguments == vec!["1".to_string()] => Ok(()),
            other => Err(format!("expected [\"1\"], got {other:?}")),
        }
    }

    /// #9086: a file with many tests that call the queried name was
    /// re-parsed once per test (quadratic on a generic-heavy file). The
    /// import answer is per file, so the scan count tracks files, not tests.
    #[test]
    fn tests_call_name_scans_each_file_once_not_once_per_test() -> Result<(), String> {
        use crate::analysis::facts::OwnedRustIndex;
        let mut source = String::from("fn parse(x: u8) -> u8 { x }\n");
        for n in 0..60 {
            source.push_str(&format!(
                "#[test]\nfn t{n}() {{ assert_eq!(parse({n}), {n}); }}\n"
            ));
        }
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new("tests/many.rs"),
            &source,
        )?;
        let index = RustIndex::from_owned(OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(PathBuf::from("tests/many.rs"), facts)]
                .into_iter()
                .collect(),
            ..Default::default()
        });
        if index.tests().len() < 60 {
            return Err(format!("fixture built {} tests", index.tests().len()));
        }
        super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
        // No test matches, so `any` cannot short-circuit: all 60 tests are
        // evaluated and a per-test (uncached) import scan would count 60.
        if tests_call_matching(&index, "parse", |_| false) {
            return Err("matcher rejects every kind".to_string());
        }
        let scans = super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
        if scans != 1 {
            return Err(format!("expected one scan for one file, saw {scans}"));
        }
        Ok(())
    }

    /// #9086: a test that never calls the queried name as a free call must
    /// not trigger the import scan at all.
    #[test]
    fn tests_that_do_not_call_the_name_never_scan_imports() -> Result<(), String> {
        use crate::analysis::facts::OwnedRustIndex;
        let mut source = String::from("fn parse(x: u8) -> u8 { x }\nfn other(x: u8) -> u8 { x }\n");
        for n in 0..20 {
            source.push_str(&format!(
                "#[test]\nfn t{n}() {{ assert_eq!(other({n}), {n}); }}\n"
            ));
        }
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new("tests/few.rs"),
            &source,
        )?;
        let index = RustIndex::from_owned(OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(PathBuf::from("tests/few.rs"), facts)]
                .into_iter()
                .collect(),
            ..Default::default()
        });
        super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
        if tests_call_name(&index, "parse") {
            return Err("no test calls `parse`".to_string());
        }
        let scans = super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
        if scans != 0 {
            return Err(format!("expected no scan, saw {scans}"));
        }
        Ok(())
    }

    #[test]
    fn nested_call_splits_inner_arguments() -> Result<(), String> {
        match split_call_arguments_text("foo(inner(2))", "inner") {
            Some(arguments) if arguments == vec!["2".to_string()] => Ok(()),
            other => Err(format!("expected [\"2\"], got {other:?}")),
        }
    }

    #[test]
    fn receiver_path_and_spaced_calls_stay_rejected() -> Result<(), String> {
        for (text, callee) in [
            ("word.validate()", "validate"),
            ("internal::inner(..)", "inner"),
            ("inner (2)", "inner"),
            ("my_inner(2)", "inner"),
        ] {
            if is_direct_call_site(text, callee) {
                return Err(format!("expected no direct site in {text:?}"));
            }
            if split_call_arguments_text(text, callee).is_some() {
                return Err(format!("expected no split in {text:?}"));
            }
        }
        Ok(())
    }
    fn scopes(source: &str, line: usize, name: &str) -> Option<Vec<BlockScope>> {
        let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
        scopes_enclosing_fn(&masked, line, name)
    }

    #[test]
    fn a_bare_call_binds_only_within_one_plain_module_scope() {
        let module = || BlockScope::Module("m".to_string());
        assert!(scopes_allow_a_bare_call(&[], &[]));
        assert!(scopes_allow_a_bare_call(&[module()], &[module()]));
        assert!(!scopes_allow_a_bare_call(&[module()], &[]));
        let imp = || BlockScope::Impl("impl Unit".to_string());
        assert!(!scopes_allow_a_bare_call(&[imp()], &[imp()]));
        assert!(!scopes_allow_a_bare_call(
            &[BlockScope::Opaque(3)],
            &[BlockScope::Opaque(3)]
        ));
    }

    #[test]
    fn a_use_binding_a_builtin_integer_name_or_a_glob_is_found() {
        for source in [
            "use ext::Wide as i64;\n",
            "use ext::i64;\n",
            "use ext::{a, i64};\n",
            "use ext::*;\n",
            "pub use ext::prelude::*;\n",
            "use std::io::*;\n",
        ] {
            assert!(file_use_binds_name(source, "i64", Some(&[])), "{source}");
        }
        for source in [
            "use ext::Wide as Other;\n",
            "use ext::{a, b};\n",
            "use ext::i32;\n",
            "fn f() {}\n",
        ] {
            assert!(!file_use_binds_name(source, "i64", Some(&[])), "{source}");
        }
        // A parent glob is exempt only beside, never around, the function.
        let tests_glob = "fn f() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n";
        assert!(!file_use_binds_name(tests_glob, "i64", Some(&[])));
        assert!(file_use_binds_name(tests_glob, "i64", None));
        for source in [
            "use super::*;\nfn f() {}\n",
            "use self::*;\nfn f() {}\n",
            "mod m {\n    use super::*;\n    fn f() {}\n}\n",
        ] {
            let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
            let line = source.lines().position(|l| l.contains("fn f")).unwrap_or(0) + 1;
            let scopes = scopes_enclosing_fn(&masked, line, "f");
            assert!(
                file_use_binds_name(source, "i64", scopes.as_deref()),
                "{source}"
            );
        }
    }

    #[test]
    fn a_callee_named_only_as_a_call_survives_the_binding_scan() {
        let named = |text: &str| caller_names_callee_only_as_a_call(text, "inner");
        assert!(named("fn outer(x: i64) -> i64 {\n    inner(x) + 1\n}"));
        assert!(named(
            "fn outer(x: i64) -> i64 {\n    inner(x) + inner(1)\n}"
        ));
        // A longer name that contains the callee is a different identifier.
        assert!(named(
            "fn outer(x: i64) -> i64 {\n    inner_two(x) + inner(1)\n}"
        ));
        for refused in [
            "fn outer(x: i64, inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64, (inner, _y): (fn(i64) -> i64, i64)) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64, mut inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64, &inner: &fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64, ref inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64, [inner, _]: [fn(i64) -> i64; 2]) -> i64 {\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    const inner: fn(i64) -> i64 = |v| v;\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    static inner: fn(i64) -> i64 = |v| v;\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    let (inner, _) = (|v: i64| v, 0);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    let inner = |v: i64| v;\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    fn inner(v: i64) -> i64 {\n        v\n    }\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    use other::*;\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    use other::inner as inner;\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    macro_rules! helper { () => {}; }\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    r#inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    struct inner(i64);\n    inner(x).0\n}",
            "fn outer(x: i64) -> i64 {\n    enum inner { A(i64) }\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    union inner(i64);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    type inner(i64);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    trait inner(i64);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    mod inner(i64);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    macro inner(i64);\n    inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    other::inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    x.inner(x)\n}",
            "fn outer(x: i64) -> i64 {\n    match Some(x) { Some(inner) => inner(x), None => 0 }\n}",
            "fn outer(x: i64) -> i64 {\n    (|inner: fn(i64) -> i64| inner(x))(|v| v)\n}",
        ] {
            assert!(!named(refused), "{refused}");
        }
    }

    #[test]
    fn enclosing_scopes_read_modules_impls_and_function_bodies_by_whole_word() {
        let source = "mod a {\n    pub fn die() {}\n}\nfn outer(_x: impl Copy) {\n    impl Z {\n        fn grow2() {}\n    }\n}\nfn implode() {\n    fn inner() {}\n}\nimpl<T: Tr> W<T> {\n    fn m() {}\n}\n";
        assert_eq!(
            scopes(source, 2, "die"),
            Some(vec![BlockScope::Module("a".to_string())])
        );
        // `outer`'s `impl Copy` argument does not hide its own body, and the
        // nested `impl Z` block is an impl scope inside it.
        let nested = scopes(source, 6, "grow2");
        assert!(matches!(
            nested.as_deref(),
            Some([BlockScope::Opaque(_), BlockScope::Impl(header)]) if header == "impl Z"
        ));
        // A name that merely contains `impl` is still a function body.
        assert!(matches!(
            scopes(source, 10, "inner").as_deref(),
            Some([BlockScope::Opaque(_)])
        ));
        assert!(matches!(
            scopes(source, 13, "m").as_deref(),
            Some([BlockScope::Impl(header)]) if header.starts_with("impl<T")
        ));
        // An item missing from its line is not located.
        assert_eq!(scopes(source, 1, "die"), None);
    }

    #[test]
    fn enclosing_scopes_distinguish_one_line_modules() {
        let source = "mod a { pub fn die() {} } fn grow() {}\n";
        assert_eq!(
            scopes(source, 1, "die"),
            Some(vec![BlockScope::Module("a".to_string())])
        );
        assert_eq!(scopes(source, 1, "grow"), Some(Vec::new()));
    }
}
