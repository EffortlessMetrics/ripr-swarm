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
mod helper_borne;
#[cfg(test)]
mod helper_borne_tests;
pub(in crate::analysis) use helper_borne::{
    helper_typed_parameters, hosting_helper_for_call, receivers_are_entry_type_for_call,
};
mod assoc_hop;
mod dispatch_caller;
pub(in crate::analysis::classify) use assoc_hop::call_spells_type_path;
pub(in crate::analysis::classify) use dispatch_caller::established_callers;
mod audited_macro_roots;
mod macro_argument;
mod own_crate_test_hop;
mod qualified_hop;
mod returned_ledger;
mod typed_call_hop;
pub(crate) use returned_ledger::{ReturnedLedger, returned_ledger};
#[cfg(test)]
mod asserting_entry_tests;
#[cfg(test)]
mod closure_shadow_tests;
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
pub(in crate::analysis) use receiver_value::{ChangedRustFiles, single_tuple_field_type};
pub(in crate::analysis::classify) use receiver_value::{
    ReceiverSides, RecordType, integer_literal, integer_max, is_integer_type, is_receiver_cell,
    project_receiver_field, receiver_cell_value,
};
mod selected_inherent_call;
pub(in crate::analysis) use field_projection::{FieldProjectionReceipt, field_projection_receipt};
pub(in crate::analysis) use selected_inherent_call::{
    SelectedInherentCall, selected_inherent_calls,
};
#[cfg(test)]
mod rival_method_tests;
mod type_name;

use super::value_transfer::ExactInputs;
use crate::analysis::facts::{CallFact, FunctionImplContext, FunctionSummary, RustIndex};
use crate::analysis::syntax::unraw_identifier;
use std::collections::{BTreeMap, BTreeSet};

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
    /// entry needs the stricter identity rules, and the hop establishes
    /// reach; it forwards a result only through the tail rule's exact
    /// qualified-call shape (`qualified_hop::own_module_qualifier`, #5330)
    /// and never carries an effect or data-carrier proof. Preserve this provenance through chains.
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
#[cfg(test)]
pub(crate) fn ambiguous_helper_entry_called_by_tests<'a>(
    chain: &'a HelperChain,
    index: &'a RustIndex,
) -> Option<&'a str> {
    ambiguous_helper_entry_called_by_tests_of(chain, index, None)
}

/// [`ambiguous_helper_entry_called_by_tests`] for a chain resolved from
/// `owner`, the changed function. When the uniqueness stop is the owner's
/// own name (no hop was resolved), a test call spelled through another
/// same-named function's self type does not enter: `ByteSize::kb(..)` is
/// never the free `fn kb`, so a test suite that calls only the associated
/// function leaves the free one with no test path instead of an identity
/// unknown (#18921).
pub(crate) fn ambiguous_helper_entry_called_by_tests_of<'a>(
    chain: &'a HelperChain,
    index: &'a RustIndex,
    owner: Option<&FunctionSummary>,
) -> Option<&'a str> {
    let stop_name = uniqueness_refusal_callee(chain)?;
    if tests_enter_uniqueness_stop(chain, index, stop_name, owner) {
        return Some(stop_name);
    }
    // [`callee_is_unique`] for every caller at once: a shared method name can
    // have thousands of callers, and each caller is itself one definition.
    let mut definitions: BTreeMap<&str, usize> = BTreeMap::new();
    for function in index.functions().iter() {
        *definitions
            .entry(unraw_identifier(&function.name))
            .or_default() += 1;
    }
    let callee_id = owner.map(|function| &function.id);
    let mut extras: Vec<&str> = direct_callers(stop_name, callee_id, index)
        .into_iter()
        .filter(|caller| {
            definitions.get(unraw_identifier(&caller.name)) != Some(&1)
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

fn tests_enter_uniqueness_stop(
    chain: &HelperChain,
    index: &RustIndex,
    stop_name: &str,
    owner: Option<&FunctionSummary>,
) -> bool {
    match uniqueness_stop_hop(chain, stop_name) {
        Some(function) => {
            // A bare call never runs an associated function (#21301).
            tests_call_function(index, function)
                || !matches!(
                    function.item.container,
                    crate::analysis::facts::FunctionContainer::Inherent { .. }
                ) && tests_call_unresolved_name(index, stop_name)
        }
        // With no hop resolved, the stop is the chain's own root. When that
        // root is the changed owner, a call spelled through a sibling's own
        // type (`ByteSize::kb` beside a free `kb`) is not the owner (#18921).
        None => match owner.filter(|owner| chain.hops.is_empty() && owner.name == stop_name) {
            Some(owner) => tests_call_matching(index, stop_name, |kind| {
                kind_is_workspace_entry(index, stop_name, kind)
                    && !kind_names_a_sibling_type(index, owner, kind)
            }),
            None => tests_call_name(index, stop_name),
        },
    }
}

/// `T::name(` where `T` is the self type of another workspace `name` and
/// cannot be `owner`'s. Only that positive identification removes an entry:
/// a qualifier that is no impl's self type (a module path such as
/// `units::kb`, a type alias, a renamed import) stays whatever
/// [`kind_is_workspace_entry`] made of it, so the owner-bound rule never
/// turns an unresolved qualifier into "no test calls the owner" (#18921).
fn kind_names_a_sibling_type(
    index: &RustIndex,
    owner: &FunctionSummary,
    kind: &NamedEntryKind,
) -> bool {
    let NamedEntryKind::TypePath(self_type) = kind else {
        return false;
    };
    !owner.impl_context.may_be_target_of_type_path(self_type)
        && index.functions().iter().any(|function| {
            function.name == owner.name
                && matches!(
                    &function.impl_context,
                    FunctionImplContext::Impl { self_type: own } if own == self_type
                )
        })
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
                                    call,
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
    // classification worker's scope (one per worker of the Rust language
    // analysis, not one per run) computes each answer once.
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
    call: &crate::analysis::facts::CallFact,
) -> bool {
    let body_line = call.line.saturating_sub(subject.start_line);
    let call_offset = crate::analysis::extract::direct_call_start_offset_in_body(
        subject.body,
        body_line,
        name,
        call.text.as_ref(),
    );
    let lexical = index
        .files()
        .get(subject.file)
        .is_some_and(|facts| facts.used_lexical_fallback);
    match call_offset {
        Some(offset) => {
            if lexical {
                let masked = crate::analysis::extract::mask_comments_and_strings(subject.body);
                crate::analysis::extract::ShadowAuthority::LexicalMaskedBody
                    .body_shadows_call_at(&masked, name, offset, body_line)
            } else {
                crate::analysis::extract::ShadowAuthority::ParserBodyFacts {
                    nested_fn_names: subject.nested_fn_names,
                    let_bindings: subject.let_bindings,
                }
                .body_shadows_call_at("", name, offset, body_line)
            }
        }
        None => {
            let authority = if lexical {
                crate::analysis::extract::ShadowAuthority::LexicalMaskedBody
            } else {
                crate::analysis::extract::ShadowAuthority::ParserBodyFacts {
                    nested_fn_names: subject.nested_fn_names,
                    let_bindings: subject.let_bindings,
                }
            };
            authority.body_shadows_callee_on_line_of(subject.body, name, body_line)
        }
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
                            call,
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
                Some(character)
                    if crate::analysis::is_name_letter(character) || character == '_' =>
                {
                    false
                }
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

/// Whether a recorded call text names `plain_name` only as the item it
/// declares (`fn unit(&self) -> u64 {`): the index records a function's own
/// header line with its calls. A one-line body that also calls the name
/// (`fn unit(&self) -> u64 { self.0.unit() }`) is a call.
fn is_only_the_item_header(text: &str, plain_name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut header = false;
    for (start, _) in masked.match_indices(plain_name) {
        let before = &masked[..start];
        if before.ends_with(is_word) || masked[start + plain_name.len()..].starts_with(is_word) {
            continue;
        }
        if !prefix_introduces_fn_item(before.strip_suffix("r#").unwrap_or(before)) {
            return false;
        }
        header = true;
    }
    header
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
    while start > 0
        && ((bytes[start - 1].is_ascii_alphanumeric() || !bytes[start - 1].is_ascii())
            || bytes[start - 1] == b'_')
    {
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
    callee_is_unique_in(&index.functions(), callee_name)
}

/// Whether `owner` is the only function of its name once test functions are
/// set aside (#20458). `#[test] fn sign()` beside `Cmp::sign` returns nothing,
/// so no compared operand can be a call of it.
pub(crate) fn owner_is_unique_beside_tests(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let name = unraw_identifier(&owner.name);
    let tests = index.tests();
    !name.is_empty()
        && index
            .functions()
            .iter()
            .filter(|function| unraw_identifier(&function.name) == name)
            .filter(|function| {
                !tests.iter().any(|test| {
                    test.name == function.name
                        && test.file == function.file
                        && test.start_line == function.start_line
                })
            })
            .count()
            == 1
}

/// [`callee_is_unique`] over an already-read function slice (#15049).
fn callee_is_unique_in(
    functions: &crate::analysis::facts::FactSlice<'_, FunctionSummary>,
    callee_name: &str,
) -> bool {
    let name = unraw_identifier(callee_name);
    let mut definitions = functions
        .iter()
        .filter(|function| unraw_identifier(&function.name) == name);
    // The chain resolves its callee by the recorded spelling. Either spelling
    // competes for that name, including a rival declared with `r#`.
    !name.is_empty()
        && definitions
            .next()
            .is_some_and(|only| only.name == callee_name)
        && definitions.next().is_none()
}

/// The one function `callee_name` names for the production chain (#18829),
/// or `None` when the name is ambiguous there.
///
/// Same-named definitions that live only in integration-test targets (plain
/// files under `tests/`) are other entities: such a target compiles as its
/// own crate, so its helper `comparator` can never be the private
/// `fn comparator` of `src/`, and a production caller cannot name it either.
/// When exactly one definition remains outside those targets and it is
/// private to its crate, that definition is the only one a production caller
/// can bind, so it is the chain's callee. A public definition stays
/// ambiguous (a test target may import it under the same name), as does any
/// unreadable placement: every other shape keeps [`callee_is_unique`].
///
/// Index order is file order, so the first function of the name can be the
/// test target's helper (`crates/support/tests/api.rs` sorts before
/// `src/lib.rs`). Every by-name lookup on the chain path therefore reads
/// the callee through this function, never through a first match.
pub(crate) fn production_chain_callee<'a>(
    callee_name: &str,
    index: &'a RustIndex,
) -> Option<&'a FunctionSummary> {
    production_chain_callee_in(&index.functions(), callee_name, index)
}

/// [`production_chain_callee`] over an already-read function slice, so a
/// caller that also needs the slice reads the index once (#15049).
fn production_chain_callee_in<'a>(
    functions: &crate::analysis::facts::FactSlice<'a, FunctionSummary>,
    callee_name: &str,
    index: &RustIndex,
) -> Option<&'a FunctionSummary> {
    // A raw spelling declares the same Rust name (`r#weight` is `weight`), so
    // either spelling competes here as it does in [`callee_is_unique`]. The
    // chain resolves its callee by the recorded spelling, so the one
    // definition must also carry `callee_name` as written.
    let name = unraw_identifier(callee_name);
    if name.is_empty() {
        return None;
    }
    let mut named = functions
        .iter()
        .filter(|function| unraw_identifier(&function.name) == name);
    let first = named.next()?;
    if named.next().is_none() {
        return (first.name == callee_name).then_some(first);
    }
    let mut outside_test_targets = functions.iter().filter(|function| {
        unraw_identifier(&function.name) == name
            && !super::call_identity::is_plain_integration_test_file(index, &function.file)
    });
    let (Some(only), None) = (outside_test_targets.next(), outside_test_targets.next()) else {
        return None;
    };
    (only.name == callee_name && super::call_identity::owner_is_private_to_its_crate(index, only))
        .then_some(only)
}

/// The callee a by-name lookup on the chain path reads: the production
/// chain's one definition ([`production_chain_callee`]) when the name has
/// one, otherwise the first function of the name. The fallback is the
/// reading a name admitted by type alone (#19010,
/// [`inherent_method_unique_for_type_name`]) had before #18829; it is never
/// reached for a name admitted through [`production_chain_callee`].
fn chain_lookup_callee<'a>(callee_name: &str, index: &'a RustIndex) -> Option<&'a FunctionSummary> {
    let functions = index.functions();
    production_chain_callee_in(&functions, callee_name, index).or_else(|| {
        functions
            .iter()
            .find(|function| unraw_identifier(&function.name) == unraw_identifier(callee_name))
    })
}

/// Whether the chain may climb above `caller` by its name (#18829). The
/// climb reads callers of `caller.name`; when that name is admitted only for
/// its one private production definition ([`production_chain_callee`]),
/// those are callers of that definition. A same-named function of an
/// integration-test target is another entity, so climbing from it would
/// splice the production function's callers above a hop they never reach.
fn caller_is_its_names_chain_definition(caller: &FunctionSummary, index: &RustIndex) -> bool {
    // The admitted definition is the one outside integration-test targets,
    // so only a caller inside such a target can be another entity. The path
    // check comes first and costs no indexed read (#15049 read budget).
    !super::call_identity::is_plain_integration_test_file(index, &caller.file)
        || production_chain_callee(&caller.name, index).is_none_or(|definition| {
            definition.file == caller.file && definition.start_line == caller.start_line
        })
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

/// The impl type of `function` when it is an inherent method with a plain
/// single-segment impl type (#19010).
fn inherent_self_type_of(function: &FunctionSummary) -> Option<&str> {
    use crate::analysis::facts::FunctionContainer;
    match &function.item.container {
        FunctionContainer::Inherent { self_ty } if is_identifier(self_ty) => Some(self_ty),
        _ => None,
    }
}

/// The type a chain callee is typed by when the climb above it reads callers
/// by that type (#19010): an inherent method's impl type, or (#5334) the type
/// of an inherent associated function or of the one standard `FromStr` impl.
fn chain_callee_type<'a>(function: &'a FunctionSummary, index: &RustIndex) -> Option<&'a str> {
    inherent_self_type_of(function).or_else(|| assoc_hop::assoc_callee_type(function, index))
}

/// #19010: whether the inherent method `name` of `ty` is the one function of
/// its name for that type while other types' inherent methods share the name:
/// exactly one function named `name` is an inherent method of `ty`, every
/// other function of that name is an inherent method of a different type, and
/// the workspace declares one type named `ty`. A name shared with a free
/// function, a trait method or a second impl of the same type declines, as
/// does a type name two modules both declare (#18352).
fn inherent_method_unique_for_type_name(name: &str, ty: &str, index: &RustIndex) -> bool {
    use crate::analysis::facts::FunctionContainer;
    let mut own = 0usize;
    for function in index
        .functions()
        .iter()
        .filter(|function| function.name == name)
    {
        match &function.item.container {
            FunctionContainer::Inherent { self_ty } if self_ty == ty => own += 1,
            FunctionContainer::Inherent { self_ty } if is_identifier(self_ty) => {}
            _ => return false,
        }
    }
    own == 1 && super::owner_pin::workspace_type_name_count(ty, index) == 1
}

/// #19010: [`callee_is_unique`] for an entry that is an inherent method: the
/// name is unique, or unique for the method's own impl type
/// ([`inherent_method_unique_for_type_name`]).
pub(crate) fn inherent_entry_is_unique(entry: &FunctionSummary, index: &RustIndex) -> bool {
    callee_is_unique(&entry.name, index)
        || inherent_self_type_of(entry)
            .is_some_and(|ty| inherent_method_unique_for_type_name(&entry.name, ty, index))
}

/// The functions that call `callee_name` directly. The callee itself
/// (`exclude_caller_id`) is omitted when it self-calls; a distinct
/// same-named forwarder is kept (#19605).
pub(crate) fn direct_callers<'a>(
    callee_name: &str,
    exclude_caller_id: Option<&crate::domain::SymbolId>,
    index: &'a RustIndex,
) -> Vec<&'a FunctionSummary> {
    let plain = unraw_identifier(callee_name);
    index
        .functions()
        .iter()
        .filter(|function| {
            exclude_caller_id.is_none_or(|id| function.id != *id)
                && function
                    .calls
                    .iter()
                    .any(|call| unraw_identifier(&call.name) == plain)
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
    let (head, _) = constructed_head(receiver)?;
    let ty = head
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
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

/// The text before the outermost trailing bracket group of `receiver`, and
/// that group's closing bracket (`}` or `)`). `None` when the receiver does
/// not end in a balanced group.
fn constructed_head(receiver: &str) -> Option<(&str, char)> {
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
    Some((receiver[..start?].trim_end(), close_char))
}

/// The impl type a receiver expression is literally a value of (#18010),
/// for the same-name rival path where a wrong bind credits another type's
/// method: a struct literal `P { .. }`, a tuple constructor `P(..)`, `Self`
/// forms inside `impl P`, or `P::f(..)` only when `f` is the one inherent
/// associated function of `P` declared to return `Self` or `P`. A path call
/// whose return type is anything else (`P::into_q(..)` returns `Q`), a
/// generic or turbofish head, a deeper path or a method-call head is not
/// typed.
fn literal_receiver_type(
    receiver: &str,
    caller: &FunctionSummary,
    index: &RustIndex,
) -> Option<MethodReceiver> {
    let (head, close) = constructed_head(receiver)?;
    let token = head
        .rsplit(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == ':'))
        .next()
        .unwrap_or("");
    if token.is_empty() || !head.ends_with(token) {
        return None;
    }
    // `x.Name(..)`, `a::<T>(..)`, `&P { .. }`-like prefixes that are not the
    // token itself are not a bare constructor path.
    if head[..head.len() - token.len()].ends_with('.') {
        return None;
    }
    // A generic parameter named like a workspace type (`fn top<P: Maker>`)
    // is not that type: `P { .. }` or `P::make(..)` there is unknown. Nor is a
    // name an alias, import or binding may give another meaning.
    let resolve = |name: &str| -> Option<String> {
        if name == "Self" {
            impl_self_type(caller)
        } else if crate::analysis::test_grip_evidence::generic_parameter_may_shadow(
            caller, name, index,
        ) || type_name::type_name_may_be_ambiguous(name, index)
            || type_name::caller_may_rebind_type_name(
                caller,
                name,
                close == ')' && !token.contains("::"),
                index,
            )
        {
            None
        } else {
            Some(name.to_string())
        }
    };
    let upper = |name: &str| name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let segments: Vec<&str> = token.split("::").collect();
    match segments.as_slice() {
        [name] if upper(name) && is_identifier(name) => {
            // `P(..)` is a tuple constructor only when no workspace function
            // shares the name: a `non_snake_case` `fn P(..) -> Q` returns
            // another type, so the call does not type the receiver.
            if close == ')'
                && index
                    .functions()
                    .iter()
                    .any(|candidate| candidate.name == *name)
            {
                return None;
            }
            resolve(name).map(MethodReceiver::Constructed)
        }
        [name, function] if close == ')' && upper(name) && is_identifier(function) => {
            let ty = resolve(name)?;
            // Read once per constructor: a workspace may call it thousands of
            // times.
            index
                .call_identity_memos
                .memo_flag(format!("constructs_own_type:{ty}::{function}"), || {
                    constructs_own_type(&ty, function, index)
                })
                .then_some(MethodReceiver::Constructed(ty))
        }
        _ => None,
    }
}

/// Whether `ty::function` is the one inherent, plain associated function of
/// that name on `ty` and is declared to return `Self` or `ty`.
fn constructs_own_type(ty: &str, function: &str, index: &RustIndex) -> bool {
    let mut defined = index.functions().iter().filter(|candidate| {
        candidate.name == function && impl_self_type(candidate).as_deref() == Some(ty)
    });
    let (Some(definition), None) = (defined.next(), defined.next()) else {
        return false;
    };
    let inherent = matches!(
        &definition.item.container,
        crate::analysis::facts::FunctionContainer::Inherent { .. }
    );
    let Some(returned) = super::owner_pin::declared_return_type(&definition.body) else {
        return false;
    };
    let before_fn = definition.body.split("fn ").next().unwrap_or("");
    let plain = !before_fn.split_whitespace().any(|word| word == "async");
    inherent && !definition.item.has_self_param && plain && (returned == "Self" || returned == ty)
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
    own_line_method_site_with(caller, call, callee_name, &constructed_receiver)
}

fn own_line_method_site_with(
    caller: &FunctionSummary,
    call: &crate::analysis::facts::CallFact,
    callee_name: &str,
    typer: &dyn Fn(&str) -> Option<MethodReceiver>,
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
    let constructed = typer(receiver.trim_end())?;
    Some((paren, constructed))
}

/// The receiver of the first `.<callee>(` occurrence in `text`, with the
/// byte index of its argument-list paren.
fn method_call_site(text: &str, callee_name: &str) -> Option<(usize, MethodReceiver)> {
    method_call_site_with(text, callee_name, &constructed_receiver)
}

fn method_call_site_with(
    text: &str,
    callee_name: &str,
    typer: &dyn Fn(&str) -> Option<MethodReceiver>,
) -> Option<(usize, MethodReceiver)> {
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
        if let Some(constructed) = typer(receiver) {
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
    call_sites_for(caller, callee_name, None, index)
}

/// [`call_sites`] for a callee the resolver already identified (#18010):
/// `exact` is the one function among same-named rivals the chain climbs
/// from, and only a method call whose receiver binds to its impl type is a
/// site. Without `exact`, the unique callee is the first function of the
/// name and a direct free-call site binds too.
fn call_sites_for(
    caller: &FunctionSummary,
    callee_name: &str,
    exact: Option<&FunctionSummary>,
    index: &RustIndex,
) -> Option<Vec<(String, Vec<String>)>> {
    let mut sites = Vec::new();
    // The unique callee the chain resolver already admitted by name;
    // a method callee additionally needs impl identity at the site.
    let callee = exact.or_else(|| chain_lookup_callee(callee_name, index));
    for call in &caller.calls {
        if call.name != callee_name {
            continue;
        }
        // #3296 review B1: a method call (`word.validate()`) or a
        // path-qualified invocation (`internal::inner(..)`) is recorded
        // under the bare callee name, and name identity is not callee
        // identity. Only a direct free-function call site may bind.
        if exact.is_none() && is_direct_call_site(&call.text, callee_name) {
            // #19913: a bare call may name a local closure or binding, not the
            // workspace function the chain resolves by name alone.
            if local_binding_shadows(
                index,
                LocalBindingSubject {
                    file: &caller.file,
                    body: caller.body.as_str(),
                    start_line: caller.start_line,
                    nested_fn_names: &caller.nested_fn_names,
                    let_bindings: &caller.let_bindings,
                },
                callee_name,
                call,
            ) {
                continue;
            }
            let arguments = direct_call_paren(&call.text, callee_name).and_then(|name_start| {
                // `direct_call_paren` is where the callee name starts.
                call_arguments(caller, call, name_start + callee_name.len())
            })?;
            sites.push((call.text.to_string(), arguments));
            continue;
        }
        // #5352: a `self.` hop inside the callee's own impl, or a call
        // on a value constructed from the callee's type, binds by impl
        // identity. Any other receiver stays unbound (fail closed).
        let Some(callee) = callee else { continue };
        let Some((paren, receiver)) = rival_aware_site(caller, call, callee_name, exact, index)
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
        let arguments = call_arguments(caller, call, paren)?;
        sites.push((call.text.to_string(), arguments));
    }
    (!sites.is_empty()).then_some(sites)
}

/// The method-call site of `call`: for a resolved same-name rival callee
/// (`exact`), only a receiver literally of its type counts
/// ([`literal_receiver_type`]); otherwise the established loose reading.
fn rival_aware_site(
    caller: &FunctionSummary,
    call: &crate::analysis::facts::CallFact,
    callee_name: &str,
    exact: Option<&FunctionSummary>,
    index: &RustIndex,
) -> Option<(usize, MethodReceiver)> {
    if exact.is_none() {
        return method_call_site(&call.text, callee_name)
            .or_else(|| own_line_method_site(caller, call, callee_name));
    }
    let typer = |receiver: &str| literal_receiver_type(receiver, caller, index);
    method_call_site_with(&call.text, callee_name, &typer)
        .or_else(|| own_line_method_site_with(caller, call, callee_name, &typer))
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
                !crate::analysis::is_name_letter(before)
                    && before != '_'
                    && before != '.'
                    && before != ':'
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

/// The argument texts of `call`, whose argument list opens at byte `paren`
/// of its recorded source line. A call fact carries only that line, so an
/// argument list rustfmt wrapped over several lines (`self.unit(\n 1,\n)`)
/// is completed from the caller's body, the same way the one-line spelling
/// reads (#18009). The line must be the body's own line at `call.line`.
pub(super) fn call_arguments(
    caller: &FunctionSummary,
    call: &crate::analysis::facts::CallFact,
    paren: usize,
) -> Option<Vec<String>> {
    if let Some(arguments) = split_masked_call_arguments(&call.text, paren) {
        return Some(arguments);
    }
    let index = call.line.checked_sub(caller.start_line)?;
    let mut lines = caller.body.lines().skip(index);
    if lines.next()?.trim() != call.text.trim() {
        return None;
    }
    let mut text = call.text.to_string();
    for line in lines.take(MAX_CALL_ARGUMENT_LINES) {
        text.push('\n');
        text.push_str(line);
        if let Some(arguments) = split_masked_call_arguments(&text, paren) {
            return Some(arguments);
        }
    }
    None
}

/// Bound on how many following lines complete a wrapped argument list. A
/// list that is still open after this many lines fails closed: the call is
/// not a call site, so the chain stops rather than binding truncated text.
const MAX_CALL_ARGUMENT_LINES: usize = 64;

/// The argument texts of the list opening at `open_paren`. The list
/// structure is found on the comment- and string-masked text (offsets are
/// preserved), so a `)` or `,` inside a comment or literal cannot close or
/// split the list early. The argument texts are sliced from the original; a
/// span holding only comment lines (a comment after a trailing comma) is not
/// an argument.
fn split_masked_call_arguments(text: &str, open_paren: usize) -> Option<Vec<String>> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let spans = argument_spans(&masked, open_paren)?;
    let uncommented = crate::analysis::language::mask_rust_comments(text);
    Some(
        spans
            .into_iter()
            .filter_map(|(start, end)| {
                // Read the argument back with only its comments blanked:
                // a literal stays verbatim, a deref (`*a`) is code, and a
                // span holding only a comment is dropped as empty.
                let argument = uncommented.get(start..end)?.trim();
                (!argument.is_empty()).then(|| argument.to_string())
            })
            .collect(),
    )
}

/// Byte ranges of the argument texts of the call whose list opens at
/// `open_paren` (the method-call form of [`split_call_arguments_text`]),
/// quote- and nesting-aware; `None` when the list never closes.
fn argument_spans(text: &str, open_paren: usize) -> Option<Vec<(usize, usize)>> {
    let base = open_paren + 1;
    let after = &text[base..];
    let mut spans = Vec::new();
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
                    spans.push((base + start, base + at));
                    return Some(spans);
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                spans.push((base + start, base + at));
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
    resolve_chain_typed(callee_name, None, index, workspace_complete, visited)
}

/// #21287: whether an index narrowed to packages answers for a callee the way
/// a whole one does: it holds the package of every function of the name, and
/// no file it left out declares the name or the type.
fn package_scope_settles(callee_name: &str, callee_type: Option<&str>, index: &RustIndex) -> bool {
    let Some(scope) = index
        .package_scope
        .as_deref()
        .filter(|_| LinkReading::follows_added_links())
    else {
        return false;
    };
    let mut named = index
        .functions()
        .iter()
        .filter(|function| unraw_identifier(&function.name) == unraw_identifier(callee_name))
        .peekable();
    let settles = named.peek().is_some()
        && named.all(|function| scope.holds_package_of(&function.file))
        && !scope.may_declare(callee_name)
        && !callee_type.is_some_and(|ty| scope.may_declare(ty));
    if settles {
        LinkReading::note_added_link();
    }
    settles
}

/// [`resolve_chain`] for a callee that may be one of several same-named
/// functions (#19010). `callee_type` is the impl type of the inherent method
/// the chain resolved to; with it, a name shared by other types' methods is
/// not a uniqueness stop, because the climb above that method binds only a
/// caller whose receiver is declared as exactly that type ([`method_hop`]).
fn resolve_chain_typed(
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let stopped = |edge: String| HelperChain {
        hops: Vec::new(),
        stop_above: Some(edge),
    };
    if !workspace_complete && !package_scope_settles(callee_name, callee_type, index) {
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
    // #19010: a name other types' methods share is admitted for the typed
    // method. #18829: a name whose other definitions live only in
    // integration-test targets is admitted for its one private production
    // definition. Either way `rival_named` stays true, so the bare-name
    // macro-argument route below is not taken.
    // One indexed read answers both uniqueness questions (#15049).
    let functions = index.functions();
    let rival_named = !callee_is_unique_in(&functions, callee_name);
    if rival_named
        && !callee_type.is_some_and(|ty| {
            inherent_method_unique_for_type_name(callee_name, ty, index)
                || assoc_hop::assoc_callee_is_unique_for_type(callee_name, ty, index)
        })
        && production_chain_callee_in(&functions, callee_name, index).is_none()
    {
        return stopped(uniqueness_stop_edge(callee_name));
    }
    if visited.contains(&callee_name.to_string()) {
        return stopped(format!(
            "recursion through helper `{callee_name}` at the transfer bound"
        ));
    }
    let mut callers = chain_callers(callee_name, index);
    // #5334: a caller whose every call of the name provably names another
    // entity (a method call, or a path through another type) is not a caller
    // of the typed associated function.
    if let Some(ty) = callee_type
        && assoc_hop::assoc_callee_is_unique_for_type(callee_name, ty, index)
    {
        callers
            .retain(|caller| !assoc_hop::caller_cannot_call_typed(caller, callee_name, ty, index));
    }
    if callers.is_empty() && rival_named {
        // #19010: the macro-argument caller reads the bare name, which a
        // shared method name does not identify.
        return stopped(format!("no static caller found for helper `{callee_name}`"));
    }
    if callers.is_empty() {
        // #6614: a unique local-macro identifier argument is the only
        // caller edge; it carries reach, never a forwarded result.
        // #18829: a function of an integration-test target cannot name a
        // crate-private callee, so a macro argument of that name there is
        // some other item of its own target, never this callee. Only a
        // strictly unique name reaches here (`rival_named` stopped above).
        let Some((caller, call_text)) = macro_argument::macro_argument_caller(callee_name, index)
            .filter(|(caller, _)| {
                !(super::call_identity::is_plain_integration_test_file(index, &caller.file)
                    && production_chain_callee(callee_name, index).is_some_and(|callee| {
                        super::call_identity::owner_is_private_to_its_crate(index, callee)
                    }))
            })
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
        return resolve_multi_caller(
            callee_name,
            callee_type,
            &callers,
            index,
            workspace_complete,
            visited,
        );
    }
    chain_through_caller(
        callers[0],
        callee_name,
        callee_type,
        index,
        workspace_complete,
        visited,
    )
}

/// [`resolve_chain`] for a callee known as one function, not only a name
/// (#18010). A name the resolver admits resolves exactly as
/// [`resolve_chain`]; see [`or_rival_method_chain`] for one it does not.
pub(crate) fn resolve_chain_for(
    callee: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    or_rival_method_chain(
        resolve_chain(&callee.name, index, workspace_complete, visited),
        callee,
        index,
        workspace_complete,
        visited,
    )
}

/// `chain` as resolved, unless it stopped at `callee` itself because other
/// functions share its name (#18010). An inherent method that shares its name
/// with another type's method then climbs through the callers whose receiver
/// is that type (`self.unit()` inside `impl P`, a constructed
/// `P { .. }.go()`), see [`resolve_rival_method_chain`]; anything else, or
/// any caller it cannot type, keeps the recorded stop. A chain the by-type
/// climb of [`resolve_chain_typed`] did resolve is never replaced.
fn or_rival_method_chain(
    chain: HelperChain,
    callee: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    if !workspace_complete || !chain.hops.is_empty() || callee_is_unique(&callee.name, index) {
        return chain;
    }
    resolve_rival_method_chain(callee, index, workspace_complete, visited).unwrap_or(chain)
}

/// The bare impl type of `callee` when it is a plain-`self` inherent method
/// whose `(name, impl type)` pair names exactly one indexed function, so a
/// receiver of that type cannot mean another definition.
fn rival_method_type(callee: &FunctionSummary, index: &RustIndex) -> Option<String> {
    use crate::analysis::facts::FunctionContainer;
    let FunctionContainer::Inherent { self_ty } = &callee.item.container else {
        return None;
    };
    if !callee.item.has_self_param || !is_identifier(self_ty) {
        return None;
    }
    let first = super::activation::signature_parameter_texts(callee)
        .into_iter()
        .next()?;
    if !is_plain_self_receiver(&first) {
        return None;
    }
    let callee_type = impl_self_type(callee)?;
    let same_pair = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == callee.name
                && impl_self_type(function).as_deref() == Some(callee_type.as_str())
        })
        .count();
    // `impl P` below a `type P = Q;` is an impl of `Q`.
    (same_pair == 1
        && !type_name::type_name_may_be_ambiguous(&callee_type, index)
        && !type_name::trait_method_may_take_the_call(&callee_type, &callee.name, index))
    .then_some(callee_type)
}

/// The chain above an inherent method that other types' methods share a
/// name with (#18010), or `None` when that is not established and the
/// uniqueness stop must stand.
///
/// Identity is the impl type, never the bare name (#5352): a caller binds
/// only through a `self` receiver inside `impl T` or a value constructed
/// from `T`. A call that binds to another same-named type's method belongs
/// to that rival and is not a caller. A production function whose call of
/// the name has a receiver ripr cannot type is another possible caller, so
/// the chain declines. Exactly one binding caller is followed, and its own
/// edge is resolved the same way, so each hop is one function.
fn resolve_rival_method_chain(
    callee: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> Option<HelperChain> {
    let callee_type = rival_method_type(callee, index)?;
    let callee_name = callee.name.as_str();
    if visited.len() >= MAX_HELPER_HOPS || visited.iter().any(|name| name == callee_name) {
        return None;
    }
    let rival_types: BTreeSet<String> = index
        .functions()
        .iter()
        .filter(|rival| rival.name == callee_name && rival.id != callee.id)
        .filter_map(impl_self_type)
        .collect();
    let mut bound: Option<&FunctionSummary> = None;
    // A same-named method that forwards here is a caller too (#19605); only
    // the callee's own recursion is left out.
    let plain_name = unraw_identifier(callee_name);
    for caller in direct_callers(callee_name, Some(&callee.id), index) {
        // A test is never a hop of the chain, whatever its receiver is.
        if caller.source_role.is_evidence_role() {
            continue;
        }
        let mut binds = false;
        for call in caller
            .calls
            .iter()
            .filter(|call| unraw_identifier(&call.name) == plain_name)
            .filter(|call| !is_only_the_item_header(&call.text, plain_name))
        {
            let receiver = rival_aware_site(caller, call, callee_name, Some(callee), index)
                .map(|(_, receiver)| receiver);
            let receiver = receiver?;
            if receiver_binds_to_type(caller, &receiver, &callee_type) {
                binds = true;
                continue;
            }
            if !rival_types
                .iter()
                .any(|rival_type| receiver_binds_to_type(caller, &receiver, rival_type))
            {
                return None;
            }
        }
        // A second binding caller declines, whatever the callers after it do.
        if binds && bound.replace(caller).is_some() {
            return None;
        }
    }
    let caller = bound?;
    let sites = call_sites_for(caller, callee_name, Some(callee), index)?;
    let multi_site = sites.len() > 1
        || sites
            .first()
            .is_some_and(|(text, _)| direct_call_count(text, callee_name) > 1);
    let crosses_package = super::related_tests::package_prefix(&caller.file)
        .zip(super::related_tests::package_prefix(&callee.file))
        .is_some_and(|(caller_package, callee_package)| caller_package != callee_package);
    if multi_site || crosses_package {
        return None;
    }
    let (call_text, arguments) = sites[0].clone();
    let hop = HelperHop {
        caller: caller.clone(),
        call_text,
        arguments,
        receiver: None,
        through_macro: false,
        multi_site: false,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: diverging_handlers(caller, callee_name, index),
    };
    let mut chain = extend_chain(hop, callee_name, index, workspace_complete, visited);
    // Nothing above `caller` resolved and its name is shared too: the stop is
    // the uniqueness refusal it would be without the typed readings, so the
    // abstention that asks which shared name a test enters (#7080) still
    // sees it.
    if chain.hops.len() == 1 && chain.stop_above.is_some() && !callee_is_unique(&caller.name, index)
    {
        chain.stop_above = Some(uniqueness_stop_edge(&caller.name));
    }
    Some(chain)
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
                    || !((bytes[start - 1].is_ascii_alphanumeric()
                        || !bytes[start - 1].is_ascii())
                        || bytes[start - 1] == b'_'));
            let after = text[end..].trim_start();
            word_start && (after.starts_with('(') || after.starts_with("::<"))
        })
        .count()
}

/// The most callers [`resolve_multi_caller`] binds one by one (#9329). A
/// callee with more direct callers declines as before.
const MAX_MULTI_CALLER_BINDINGS: usize = 8;

/// The chain with hops whose lowest caller comes first in the source, made
/// reach-only at that caller.
fn first_bound_chain(chains: &[&HelperChain]) -> Option<HelperChain> {
    let mut chain = chains
        .iter()
        .filter(|chain| !chain.hops.is_empty())
        .min_by_key(|chain| {
            chain
                .hops
                .first()
                .map(|hop| (hop.caller.file.clone(), hop.caller.start_line))
        })
        .map(|chain| (*chain).clone())?;
    let lowest = chain.hops.first_mut()?;
    lowest.multi_site = true;
    lowest.arguments = Vec::new();
    lowest.receiver = None;
    Some(chain)
}

/// A callee with more than one direct caller (#9329). The chain binds per
/// resolvable caller: each caller is resolved on its own, and the chain is
/// the one caller a test actually reaches. A caller no test reaches
/// contributes nothing, so `Display::fmt` calling the same formatter as
/// `to_string_as` neither binds nor blocks.
///
/// Fail closed: the chain declines, with the multi-caller edge named, when
/// no caller is reached, or when the callee has more than
/// [`MAX_MULTI_CALLER_BINDINGS`] callers. Two callers that are both reached
/// carry reach only (#21668): which one a test enters through decides a value.
/// One reached caller whose hop does not bind carries its own stop edge instead
/// of a chain.
fn resolve_multi_caller(
    callee_name: &str,
    callee_type: Option<&str>,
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
    let mut production_only = true;
    for caller in callers {
        let chain = chain_through_caller(
            caller,
            callee_name,
            callee_type,
            index,
            workspace_complete,
            visited,
        );
        let mut entries: Vec<&FunctionSummary> = vec![caller];
        let above = if !caller_is_its_names_chain_definition(caller, index) {
            Vec::new()
        } else if chain.hops.is_empty() {
            let mut next_visited = visited.to_vec();
            next_visited.push(callee_name.to_string());
            resolve_chain_typed(
                &caller.name,
                chain_callee_type(caller, index),
                index,
                workspace_complete,
                &next_visited,
            )
            .hops
        } else {
            chain.hops.clone()
        };
        entries.extend(above.iter().map(|hop| &hop.caller));
        // A test that calls the callee itself reaches it by a path of its
        // own, so it counts as reached (a test is never a hop).
        let is_test = caller.source_role.registers_executable_test();
        if is_test || tests_call_any(index, &entries) {
            production_only &=
                caller.source_role == crate::analysis::facts::FunctionSourceRole::Production;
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
    // #18589 (heck): `transform` runs inside eight `impl Display { fn fmt }`
    // bodies, each formatted by its own production function. When every
    // reached non-test chain already carries reach only (a hop that binds no
    // argument and forwards no result), which caller a test enters through
    // decides no value, so the first reached chain, in caller source order,
    // stands as a reach-only witness. Tests through the other callers stay
    // unrelated, which under-relates but never binds a value.
    if reached.len() > 1 {
        let mut non_test: Vec<&HelperChain> = reached
            .iter()
            .filter(|(_, is_test)| !is_test)
            .map(|(chain, _)| chain)
            .collect();
        if !non_test.is_empty()
            && non_test
                .iter()
                .all(|chain| chain.hops.iter().any(HelperHop::reach_only))
        {
            non_test.sort_by(|a, b| {
                let key = |chain: &HelperChain| {
                    chain
                        .hops
                        .first()
                        .map(|hop| (hop.caller.file.clone(), hop.caller.start_line))
                };
                key(a).cmp(&key(b))
            });
            if let Some(first) = non_test.first() {
                return (*first).clone();
            }
        }
    }
    // #21668 (glob-match): tests enter one private function through two public
    // ones. A test that runs either caller runs the callee, whatever each call
    // passes, so the first production caller stands with its hop reach only.
    // Higher up such a hop would unbind the single calls below it (#14918),
    // a test that calls the callee itself has a relation of its own, and a
    // reached test helper declines as before.
    //
    // #21212 (url): one of the reached callers may have no hop of its own, for
    // example because it writes `Host::<Cow<str>>::parse_cow(..)`. The owner
    // runs through the others either way, so the first of them stands.
    if visited.is_empty()
        && reached.len() > 1
        && production_only
        && (reached.iter().all(|(chain, _)| !chain.hops.is_empty())
            || LinkReading::follows_added_links())
    {
        LinkReading::note_added_link();
        let chains: Vec<&HelperChain> = reached.iter().map(|(chain, _)| chain).collect();
        if let Some(chain) = first_bound_chain(&chains) {
            return chain;
        }
    }
    let mut reached: Vec<HelperChain> = reached.into_iter().map(|(chain, _)| chain).collect();
    match reached.len() {
        0 => declined("; no related test reaches any of them"),
        1 => reached.remove(0),
        _ => declined("; related tests reach more than one of them"),
    }
}

/// Which links from a test through callers to the owner a classification reads.
///
/// #21212 follows calls that were not followed: a caller that spells or builds
/// the owner's type, an entry read by its type's name,
/// a test written by a macro, a test file with an unrelated crate import, and
/// an index narrowed to the changed packages. Those links show that a test may
/// run the owner; the settled ones are the links without them. A type read from
/// the parent file (#21297) is not among them: it settles which function a
/// direct call runs, in every reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum LinkReading {
    All,
    Settled,
    /// All links, for a finding whose credit would rest on a name.
    AllWithoutCredit,
}

thread_local! {
    static LINK_READING: std::cell::Cell<LinkReading> =
        const { std::cell::Cell::new(LinkReading::All) };
    static ADDED_LINK_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl LinkReading {
    pub(in crate::analysis) fn current() -> Self {
        LINK_READING.with(std::cell::Cell::get)
    }

    /// Whether the links that #21212 added are read.
    pub(in crate::analysis) fn follows_added_links() -> bool {
        Self::current() != Self::Settled
    }

    /// Records that the running classification took a link that #21212 added.
    pub(in crate::analysis) fn note_added_link() {
        ADDED_LINK_READ.with(|read| read.set(true));
    }

    /// Whether the running classification took such a link.
    pub(in crate::analysis) fn added_link_was_read() -> bool {
        ADDED_LINK_READ.with(std::cell::Cell::get)
    }

    /// Runs `read` on these links, and gives the thread back as it was. A
    /// classification always sets its own: a thread that waits inside one may
    /// take up another.
    pub(in crate::analysis) fn within<T>(self, read: impl FnOnce() -> T) -> T {
        struct Restore(LinkReading, bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                LINK_READING.with(|links| links.set(self.0));
                ADDED_LINK_READ.with(|read| read.set(self.1));
            }
        }
        let _restore = Restore(
            LINK_READING.with(|links| links.replace(self)),
            ADDED_LINK_READ.with(|read| read.replace(false)),
        );
        read()
    }
}

/// #15932 / #5334: whether the chain walk ignores a plain integration test's
/// call of a name that is a lone private production function (a test helper
/// sharing it never enters that function), and whether the rule changed a
/// decision during the current walk.
#[derive(Clone, Copy)]
struct PrivateEntryRule {
    enabled: bool,
    fired: bool,
}

thread_local! {
    static PRIVATE_ENTRY_RULE: std::cell::Cell<PrivateEntryRule> =
        const { std::cell::Cell::new(PrivateEntryRule { enabled: true, fired: false }) };
}

/// [`resolve_chain_for`] that also reports whether the private-entry rule
/// (#15932) changed which caller a test reaches. The rule may let a chain
/// progress to a real relation; when none results, the caller re-reads the
/// chain with [`resolve_chain_without_private_rule`] so the finding is
/// exactly the reading the rule-free walk gives.
pub(crate) fn resolve_chain_noting_private_rule(
    callee: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
) -> (HelperChain, bool) {
    let before = PRIVATE_ENTRY_RULE.with(std::cell::Cell::get);
    PRIVATE_ENTRY_RULE.with(|rule| {
        rule.set(PrivateEntryRule {
            enabled: true,
            fired: false,
        });
    });
    let chain = resolve_chain_for(callee, index, workspace_complete, &[]);
    let fired = PRIVATE_ENTRY_RULE.with(|rule| rule.get().fired);
    PRIVATE_ENTRY_RULE.with(|rule| rule.set(before));
    (chain, fired)
}

/// [`resolve_chain_for`] with the private-entry rule off.
pub(crate) fn resolve_chain_without_private_rule(
    callee: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
) -> HelperChain {
    let before = PRIVATE_ENTRY_RULE.with(std::cell::Cell::get);
    PRIVATE_ENTRY_RULE.with(|rule| {
        rule.set(PrivateEntryRule {
            enabled: false,
            fired: false,
        });
    });
    let chain = resolve_chain_for(callee, index, workspace_complete, &[]);
    PRIVATE_ENTRY_RULE.with(|rule| rule.set(before));
    chain
}

/// Whether any test in the index calls one of `entries` (by call-fact name; a
/// same-named method call counts, which only makes the caller look reached).
/// An inherent method entry whose name other types' methods share counts only
/// a call whose receiver is typed as the entry's own impl type (#19010): two
/// callers that each enter through a `matches` of a different type are told
/// apart by the receiver, not the name.
fn tests_call_any(index: &RustIndex, entries: &[&FunctionSummary]) -> bool {
    entries.iter().any(|entry| {
        let by_receiver_type =
            !callee_is_unique_cached(&entry.name, index) && inherent_entry_is_unique(entry, index);
        // #5334: an associated function without a receiver is entered as the
        // spelled path `Type::name(..)`, which no receiver reader types.
        let assoc_type =
            inherent_self_type_of(entry).filter(|_| !entry.item.has_self_param && by_receiver_type);
        // #15932: an integration test cannot name a function its crate does
        // not export, so its call of that name (a test helper that shares it)
        // never enters a private production entry. Only a lone production definition: several
        // same-named ones keep the abstention that names them all.
        let private_entry = super::call_identity::owner_is_private_to_its_crate(index, entry)
            && index
                .functions()
                .iter()
                .filter(|other| {
                    other.name == entry.name
                        && !super::call_identity::is_plain_integration_test_file(index, &other.file)
                })
                .count()
                == 1;
        let ignore_private_calls =
            private_entry && PRIVATE_ENTRY_RULE.with(|rule| rule.get().enabled);
        index.tests().iter().any(|test| {
            if ignore_private_calls && super::call_identity::is_plain_integration_test(index, test)
            {
                // The rule changes a decision only when this call would have
                // matched; the caller then keeps the unmodified reading when
                // no relation results ([`resolve_chain_noting_private_rule`]).
                if test.calls.iter().any(|call| call.name == entry.name) {
                    PRIVATE_ENTRY_RULE.with(|rule| {
                        rule.set(PrivateEntryRule {
                            fired: true,
                            ..rule.get()
                        });
                    });
                }
                return false;
            }
            test.calls.iter().any(|call| {
                call.name == entry.name
                    && match assoc_type {
                        Some(ty) => assoc_hop::call_spells_type_path(&call.text, &entry.name, ty),
                        None => {
                            !by_receiver_type
                                || receivers_are_entry_type_for_call(index, test, entry, call)
                        }
                    }
            })
        })
    })
}

/// The chain through one `caller` of `callee_name`: a direct free call, or
/// the method hop, then whatever resolves above `caller`.
fn chain_through_caller(
    caller: &FunctionSummary,
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
    workspace_complete: bool,
    visited: &[String],
) -> HelperChain {
    let stopped = |edge: String| HelperChain {
        hops: Vec::new(),
        stop_above: Some(edge),
    };
    let as_plain_calls = without_turbofish(caller, callee_name);
    let caller = as_plain_calls.as_ref().unwrap_or(caller);
    // #19010: a callee whose name other types' methods share binds only
    // through a receiver declared as exactly its own type. The free-call,
    // qualified and `self.` routes below read the callee by name alone, so a
    // same-named method of another type could satisfy them.
    if callee_type.is_some() && !callee_is_unique(callee_name, index) {
        if let Some(hop) = method_hop(caller, callee_name, callee_type, index)
            .or_else(|| assoc_hop::assoc_path_hop(caller, callee_name, callee_type, index))
            .or_else(|| assoc_hop::assoc_helper_hop(caller, callee_name, callee_type, index))
            .or_else(|| typed_call_hop::typed_call_hop(caller, callee_name, callee_type, index))
        {
            return extend_chain(hop, callee_name, index, workspace_complete, visited);
        }
        return stopped(format!(
            "call site for `{callee_name}` in `{}` does not name a receiver declared as its impl type",
            caller.name
        ));
    }
    let Some(sites) = call_sites(caller, callee_name, index) else {
        // #9329: not a direct free call. A receiver call of a unique
        // inherent method on the caller's own typed parameter is the one
        // other shape that binds.
        if let Some(hop) = method_hop(caller, callee_name, callee_type, index)
            .or_else(|| assoc_hop::assoc_path_hop(caller, callee_name, callee_type, index))
            .or_else(|| assoc_hop::assoc_helper_hop(caller, callee_name, callee_type, index))
            .or_else(|| typed_call_hop::typed_call_hop(caller, callee_name, callee_type, index))
        {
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

/// `caller` with `callee::<u8>(x)` read as `callee(x)` (#21668), or `None`
/// where it holds no such call. The types that a call names choose no other
/// function, so the hop is the one that the plain call makes.
fn without_turbofish(caller: &FunctionSummary, callee_name: &str) -> Option<FunctionSummary> {
    let body = plain_calls(&caller.body, callee_name)?;
    let mut plain = caller.clone();
    plain.body = crate::analysis::facts::SourceText::owned(body);
    for call in &mut plain.calls {
        if call.name == callee_name
            && let Some(text) = plain_calls(&call.text, callee_name)
        {
            call.text = text.as_str().into();
        }
    }
    Some(plain)
}

/// `text` without the type arguments, on one line, of each call of `name`.
fn plain_calls(text: &str, name: &str) -> Option<String> {
    let needle = format!("{name}::<");
    if !text.contains(&needle) {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut plain = String::new();
    let mut kept = 0usize;
    for (at, _) in masked.match_indices(&needle) {
        let open = at + needle.len() - 1;
        if at < kept || masked[..at].chars().next_back().is_some_and(is_word) {
            continue;
        }
        let Some(close) = closing_angle(&masked, open) else {
            continue;
        };
        if !masked[close + 1..].starts_with('(') {
            continue;
        }
        plain.push_str(text.get(kept..at + name.len())?);
        kept = close + 1;
    }
    plain.push_str(text.get(kept..)?);
    (kept > 0).then_some(plain)
}

/// Where the `<` at `open` closes, on its own line. A block, which may compare
/// with `>`, and the arrow of a function type give no answer.
fn closing_angle(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in masked.char_indices().skip_while(|(at, _)| *at < open) {
        match character {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            '{' | '-' | '\n' => return None,
            _ => {}
        }
    }
    None
}

/// Whether `caller` and the one function named `callee_name` are items of two
/// different member packages (both under a package directory). The root
/// package has no member prefix and is never counted here, so the existing
/// root-to-member reading is unchanged.
fn crosses_member_packages(caller: &FunctionSummary, callee_name: &str, index: &RustIndex) -> bool {
    let Some(caller_package) = super::related_tests::package_prefix(&caller.file) else {
        return false;
    };
    chain_lookup_callee(callee_name, index)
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
    let callee_plain = unraw_identifier(callee_name);
    let callee = chain_lookup_callee(callee_name, index);
    let callee_id = callee.map(|function| &function.id);
    let callee_is_free = callee.is_some_and(|function| {
        function.item.container == crate::analysis::facts::FunctionContainer::Free
    });
    let callee_is_crate_private = std::cell::OnceCell::new();
    // One pass over the tests, taken only when a free callee has a caller.
    let tests_by_site = std::cell::OnceCell::new();
    direct_callers(callee_name, callee_id, index)
        .into_iter()
        .filter(|caller| {
            !callee_is_free
                || caller
                    .calls
                    .iter()
                    .filter(|call| unraw_identifier(&call.name) == callee_plain)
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
/// - #18017: a name shared with other workspace functions is allowed (the
///   receiver type above is the identity), but only when the entry is the one
///   inherent function of its name on its bare impl type and no trait, trait
///   impl or unplaced function shares the name
///   (`inherent_entry_type_is_unambiguous`).
///
/// Upstream chain construction records a uniqueness `stop_above` for a shared
/// entry name; this route deliberately relates the test anyway, and the
/// readers of that stop edge still abstain on their own paths.
///
/// Not decided here (upstream chain construction, not pinned by a negative in
/// this rule): that each hop is a direct or identity-bound `self.` call. The
/// in-package condition is applied by `find_related_tests`, and a test in another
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
        // Cheapest first: most tests of a workspace never call the name, and
        // the checks between here and the call itself read signatures.
        test.calls.iter().any(|call| call.name == entry.name)
            && matches!(entry.item.container, FunctionContainer::Inherent { .. })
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
            && inherent_entry_type_is_unambiguous(index, entry)
            && test.calls.iter().any(|call| {
                call.name == entry.name
                    && mentions_only_as_receiver_call(&call.text, &entry.name)
                    // #18017: a method name shared with another workspace
                    // function is not identity, so the uniqueness refusal is
                    // not applied here; `receivers_are_entry_type_for_call` below
                    // still requires every receiver to be built as the
                    // entry's own impl type, and an import or test-local
                    // binding of the name still shadows.
                    && !test_call_is_shadowed_ignoring_uniqueness(
                        index,
                        test,
                        &entry.name,
                        call.line,
                        &BTreeSet::new(),
                    )
                    && receivers_are_entry_type_for_call(index, test, entry, call)
            })
    })
}

/// #18017: the receiver reader compares bare impl type names
/// (`impl_self_type` strips generics and module paths), so two inherent
/// functions of this name on the same bare type (`impl Foo<u8>` and
/// `impl Foo<u16>`, `a::Marks` and `b::Marks`, cfg-duplicated impls) cannot be
/// told apart by a declared receiver type. Refuse, fail closed, unless the
/// entry is the only inherent function of its name on that bare type.
///
/// A trait method of the same name can also answer `receiver.name()` on the
/// entry's type (method probing may pick `impl Trait for Marks`, a trait
/// default, or a blanket `impl<T> Trait for T` before the inherent `&mut self`
/// method), and a function whose container is not established cannot be
/// placed. So any workspace function of this name that is not a free, local
/// or inherent function refuses too.
pub(super) fn inherent_entry_type_is_unambiguous(
    index: &RustIndex,
    entry: &FunctionSummary,
) -> bool {
    use crate::analysis::facts::FunctionContainer;
    let Some(entry_type) = impl_self_type(entry) else {
        return false;
    };
    let mut same_type_inherent = 0usize;
    for function in index.functions().iter() {
        if function.name != entry.name {
            continue;
        }
        match function.item.container {
            FunctionContainer::Free | FunctionContainer::Local => {}
            FunctionContainer::Inherent { .. } => {
                if impl_self_type(function).as_deref() == Some(entry_type.as_str()) {
                    same_type_inherent += 1;
                }
            }
            FunctionContainer::TraitImpl { .. }
            | FunctionContainer::Trait { .. }
            | FunctionContainer::Unknown => return false,
        }
    }
    same_type_inherent == 1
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
    receivers_are_typed_by(
        index,
        test,
        entry,
        line,
        super::owner_pin::test_receiver_named_type,
        false,
    )
}

/// [`receivers_are_entry_type`] for a reader that also reads the UFCS call
/// `Type::method(&value, ..)` (#18029): only the repo seam arm selector, which
/// reads that form, opts in. Every other caller keeps the `.method(` reading,
/// where a UFCS mention leaves the line unproven.
pub(in crate::analysis) fn receivers_are_entry_type_reading_ufcs(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    line: &str,
) -> bool {
    receivers_are_typed_by(
        index,
        test,
        entry,
        line,
        super::owner_pin::test_receiver_named_type,
        true,
    )
}

/// The receiver reader a call line is typed by: the test's body, or a
/// helper's body (#19010).
type ReceiverTyper = fn(
    &crate::analysis::facts::TestSummary,
    &str,
    super::owner_pin::OwnerScope<'_>,
    &RustIndex,
) -> Option<String>;

fn receivers_are_typed_by(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    line: &str,
    typer: ReceiverTyper,
    read_ufcs: bool,
) -> bool {
    let Some(entry_type) = impl_self_type(entry) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    let needle = format!(".{}(", entry.name);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let ufcs = if read_ufcs {
        ufcs_call_offsets(&masked, &entry_type, &entry.name)
    } else {
        Vec::new()
    };
    if dots.len() + ufcs.len() != mentions || dots.len() + ufcs.len() == 0 {
        return false;
    }
    let scope = super::owner_pin::OwnerScope::new(&entry.name, entry.start_line, &entry.file);
    let named_entry_type = |receiver: &str| {
        typer(test, receiver, scope, index).is_some_and(|named| named == entry_type)
    };
    dots.into_iter().all(|dot| {
        receiver_expression(&masked, dot).is_some_and(|receiver| named_entry_type(&receiver))
    }) && ufcs.into_iter().all(|open| {
        // #18029: `Type::method(&value, ..)` passes the receiver first; it
        // must be a value of the entry's own type, as for `value.method(..)`.
        ufcs_first_argument(&masked, open)
            .map(strip_borrow_prefix)
            .is_some_and(&named_entry_type)
    })
}

/// A UFCS first argument without one leading borrow (`&` or `&mut `): the one
/// trimming the UFCS gate and the arm reading's receiver read share, so they
/// cannot disagree on which receiver spelling is read.
pub(in crate::analysis) fn strip_borrow_prefix(argument: &str) -> &str {
    let argument = argument.trim();
    argument.strip_prefix('&').map_or(argument, |rest| {
        let rest = rest.trim_start();
        rest.strip_prefix("mut ").map_or(rest, str::trim_start)
    })
}

/// Offsets of the `(` of every UFCS call `Type::name(` on `masked`, where
/// `Type` is spelled bare (no path above it: `other::Type::name` may be a
/// different type).
fn ufcs_call_offsets(masked: &str, entry_type: &str, name: &str) -> Vec<usize> {
    let needle = format!("{entry_type}::{name}");
    let is_path = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':';
    masked
        .match_indices(&needle)
        // A spaced qualifier (`other:: Window::name`, whitespace or a masked
        // comment after the `::`) is still a path above the type. Whitespace
        // after anything else (`return Window::name(`) is not.
        .filter(|(at, _)| {
            let before = &masked[..*at];
            let trimmed = before.trim_end();
            let before = if trimmed.ends_with("::") {
                trimmed
            } else {
                before
            };
            !before.chars().next_back().is_some_and(is_path)
        })
        .filter_map(|(at, _)| {
            let after = at + needle.len();
            let rest = &masked[after..];
            let open = after + (rest.len() - rest.trim_start().len());
            (masked.as_bytes().get(open) == Some(&b'(')).then_some(open)
        })
        .collect()
}

/// The text of the first top-level argument of the call opened at `open`,
/// `None` when the call is empty or unbalanced.
fn ufcs_first_argument(masked: &str, open: usize) -> Option<&str> {
    let mut depth = 0usize;
    for (at, byte) in masked.as_bytes().iter().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let first = masked[open + 1..at].trim();
                    return (!first.is_empty()).then_some(first);
                }
            }
            b',' if depth == 1 => {
                let first = masked[open + 1..at].trim();
                return (!first.is_empty()).then_some(first);
            }
            _ => {}
        }
    }
    None
}

/// The receiver of the one `.<entry>(` call on `line`, and the text of that
/// call's arguments (#17810, #20375).
///
/// `None` unless the receiver is a value the test built as the entry's own impl
/// type ([`receivers_are_entry_type`]). A receiver the test binds by one
/// immutable `let` in its own block reads as the value it was bound to: with no
/// `mut` and only plain integers read out of it, nothing can change it before
/// the call. A `let` that holds a `&mut` borrow can, so it is not read.
pub(in crate::analysis::classify) fn entry_receiver_and_arguments(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
    line: &str,
    let_bound: &dyn Fn(&str) -> Option<String>,
) -> Option<(String, Vec<String>)> {
    if !receivers_are_entry_type(index, test, entry, line) {
        return None;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    let needle = format!(".{}(", entry.name);
    let mut dots = masked.match_indices(&needle).map(|(dot, _)| dot);
    let dot = dots.next()?;
    if dots.next().is_some() || masked.len() != line.len() {
        return None;
    }
    let receiver = receiver_expression(&masked, dot)?;
    // The masked text blanks string literals; the raw text keeps them.
    let end = masked[..dot].trim_end().len();
    let receiver = line.get(end - receiver.len()..end)?;
    let arguments = split_call_arguments_text(line.get(dot + 1..)?, &entry.name)?;
    let receiver = if is_identifier(receiver) {
        let_bound(receiver).filter(|bound| {
            let compact: String = bound.split_whitespace().collect();
            !compact.contains("&mut") && !compact.contains("&raw")
        })?
    } else {
        receiver.to_string()
    };
    Some((receiver, arguments))
}

/// The tuple field `field` (a bare index such as `0`) that `receiver` was
/// constructed with, read through the one receiver-value authority
/// ([`receiver_cell_value`]): `Type(<int>)`, or `Type::ctor(<int>)` for a
/// unique `const fn` whose whole body is `Type(<product of its parameters>)`.
///
/// #19131: [`entry_receiver_and_arguments`] established the receiver's type
/// through the owner-pin reader, in this test's file.
pub(in crate::analysis::classify) fn receiver_tuple_field(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    receiver: &str,
    field: &str,
    binding: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let cell =
        receiver_value::receiver_cell_value_typed_in(receiver, index, binding, Some(&test.file))?;
    project_receiver_field(&cell, field)
}

/// The receiver expression ending at the `.` at `dot`: an identifier, or a
/// bracketed constructor (`Pool::default()`, `Pool { .. }`) with its type
/// path. `None` for a field or chained receiver (`a.b.grow(..)`,
/// `make().grow(..)` is a call head, read as `make()`), which is not read.
pub(super) fn receiver_expression(masked: &str, dot: usize) -> Option<String> {
    let before = masked[..dot].trim_end();
    let is_path = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':';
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
    } else if crate::analysis::is_name_letter(last) || last == '_' {
        before.len()
            - before
                .chars()
                .rev()
                .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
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
fn method_hop(
    caller: &FunctionSummary,
    callee_name: &str,
    callee_type: Option<&str>,
    index: &RustIndex,
) -> Option<HelperHop> {
    use crate::analysis::facts::FunctionContainer;
    let mut candidates = index
        .functions()
        .iter()
        .filter(|function| function.name == callee_name);
    let first = candidates.next()?;
    // #19010: the callee is the one function of its name, or, when other
    // types' methods share the name, the one inherent method of the type the
    // chain resolved (`callee_type`) that is unique for that type.
    let callee = if candidates.next().is_none() {
        first
    } else {
        let ty = callee_type?;
        if !inherent_method_unique_for_type_name(callee_name, ty, index) {
            return None;
        }
        index.functions().iter().find(|function| {
            function.name == callee_name
                && matches!(&function.item.container, FunctionContainer::Inherent { self_ty } if self_ty == ty)
        })?
    };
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
    } = or_rival_method_chain(
        if caller_is_its_names_chain_definition(caller, index) {
            resolve_chain_typed(
                &caller.name,
                chain_callee_type(caller, index),
                index,
                workspace_complete,
                &next_visited,
            )
        } else {
            // The name is admitted for another definition; this caller keeps the
            // uniqueness stop it had before that admission.
            HelperChain {
                hops: Vec::new(),
                stop_above: Some(uniqueness_stop_edge(&caller.name)),
            }
        },
        caller,
        index,
        workspace_complete,
        &next_visited,
    );
    // #18342: nothing spells a `Display`/`Debug` `fmt`, so the name-based
    // chain stops at it. The one production function that formats the
    // impl's type in the same file is the edge above it, carried as reach
    // only: formatting forwards no result to the caller's value.
    if hops.is_empty()
        && workspace_complete
        && next_visited.len() < MAX_HELPER_HOPS
        && let Some(dispatcher) =
            super::related_tests::fmt_dispatch_production_caller(index, caller)
        && !next_visited.contains(&dispatcher.name)
    {
        let dispatch_hop = HelperHop {
            caller: dispatcher.clone(),
            call_text: String::new(),
            arguments: Vec::new(),
            receiver: None,
            through_macro: true,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: transparent_macro_name_rebound(&dispatcher.body, index),
            verified_macro_roots: audited_macro_roots::verified_macro_roots(dispatcher, index),
            diverging_handlers: Vec::new(),
        };
        let above = extend_chain(
            dispatch_hop,
            &caller.name,
            index,
            workspace_complete,
            &next_visited,
        );
        let mut resolved = vec![hop];
        resolved.extend(above.hops);
        return HelperChain {
            hops: resolved,
            stop_above: above.stop_above,
        };
    }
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
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || !byte.is_ascii() || byte == b'_';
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
                    .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && tail
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_');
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
    if !callee_is_unique_cached(callee, index)
        || index
            .package_scope
            .as_deref()
            .is_some_and(|scope| scope.may_declare(callee))
    {
        return true;
    }
    test_call_is_shadowed_ignoring_uniqueness(index, test, callee, call_line, own_package_crates)
}

/// [`test_call_is_shadowed_with`] without the workspace-uniqueness refusal:
/// only a foreign import or a test-local binding of `callee` shadows. For a
/// receiver call whose type identity is established by the caller (#18017),
/// where the shared method name is no longer the identity.
fn test_call_is_shadowed_ignoring_uniqueness(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    callee: &str,
    call_line: usize,
    own_package_crates: &BTreeSet<String>,
) -> bool {
    test_file_imports_foreign_callee(index, test, callee, own_package_crates)
        || test_body_shadows_name(index, test, callee, call_line)
}

/// [`test_call_is_shadowed_for_entry`] without the reading of local bindings:
/// `entry`'s name is ambiguous in the workspace, or the test's file imports
/// it from elsewhere. For a caller that reads the bindings itself by lexical
/// scope (`let version = version(..)`, #5334).
pub(crate) fn entry_name_is_rivalled_or_imported(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    entry: &FunctionSummary,
) -> bool {
    !callee_is_unique_cached(&entry.name, index)
        || test_file_imports_foreign_callee(
            index,
            test,
            &entry.name,
            &own_package_library_names(index, test, entry),
        )
}

fn test_file_imports_foreign_callee(
    index: &RustIndex,
    test: &crate::analysis::facts::TestSummary,
    callee: &str,
    own_package_crates: &BTreeSet<String>,
) -> bool {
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
    source_imports_foreign_entry_among(source, callee, &crate_names)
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
    let authority = if parser_backed {
        ShadowAuthority::ParserBodyFacts {
            nested_fn_names: &test.nested_fn_names,
            let_bindings: &test.let_bindings,
        }
    } else {
        ShadowAuthority::LexicalMaskedBody
    };
    authority.body_shadows_callee_on_line_of(&test.body, callee, body_line)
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
///
/// #23587: the pin also has to show that the pinned call ran the changed
/// line ([`chain_entry_call_runs_line`]).
pub(crate) fn chain_entry_pin_admits(
    owner: &FunctionSummary,
    (probe_expression, probe_line): (&str, usize),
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
    let owner_name = owner.name.as_str();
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
            .is_none_or(|c| !crate::analysis::is_name_letter(c) && c != '_');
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
    let qualified = super::own_crate_qualified_owner_path(index, test, &entry.caller);
    if !chain_entry_call_runs_line(
        owner,
        probe_line,
        chain,
        (test, &assertion.text),
        qualified.as_deref(),
        index,
    ) {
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

/// #23587: whether the entry call `assertion_text` pins is shown to run the
/// owner's changed line. A pin of a value the line never produced says
/// nothing about the change. Shown means one of:
///
/// - every call of the owner that returns runs the line
///   ([`super::line_reach`], `Always`);
/// - every other exit is empty and the assertion holds only for a filled
///   result (`UnlessEmpty`);
/// - the chain hands the owner's result back as it is, and the pinned
///   literal is a value no other exit returns
///   ([`super::owner_result_comes_from_line`]);
/// - the literal arguments the chain forwards unchanged run the owner to the
///   line, by the same control-flow reading that withholds the direct
///   route's pin ([`super::owner_call_surely_reaches_line`]).
fn chain_entry_call_runs_line(
    owner: &FunctionSummary,
    line: usize,
    chain: &HelperChain,
    (test, assertion_text): (&crate::analysis::facts::TestSummary, &str),
    qualified_entry_path: Option<&str>,
    index: &RustIndex,
) -> bool {
    use super::LineReach;
    // With no hop the assertion calls the owner itself.
    let entry = chain.hops.last().map_or(owner, |hop| &hop.caller);
    let gate = super::owner_line_gate(owner, line);
    if gate == super::LineGate::Attributed || owner_macro_may_be_rebound(owner, index) {
        return false;
    }
    // `line_reach` reads braces as text, so a brace in a condition head can
    // hide the branch from it. The syntax tree decides whether the line sits
    // in code a call may skip.
    let reach = match gate {
        super::LineGate::Clear => {
            super::line_reach(&owner.body, line.saturating_sub(owner.start_line))
        }
        _ => LineReach::Unknown,
    };
    let filled = || {
        let operands = super::reveal::equality_operands(assertion_text);
        super::shows_a_filled_result(
            assertion_text,
            operands
                .as_ref()
                .map(|[left, right]| [left.as_str(), right.as_str()]),
            super::callee_for_function(entry),
        )
    };
    if reach == LineReach::Always || (reach == LineReach::UnlessEmpty && filled()) {
        return true;
    }
    let arguments = crate::analysis::test_grip_evidence::compared_owner_call_arguments(
        entry,
        assertion_text,
        qualified_entry_path,
        test,
    );
    // A literal an assertion pins says nothing unless the compared value is
    // the call's own result.
    let compares_the_call = arguments.is_some()
        || (entry.impl_context != crate::analysis::facts::FunctionImplContext::Free
            && super::reveal::equality_operands(assertion_text).is_some_and(|operands| {
                let method = format!(".{}(", entry.name);
                operands
                    .iter()
                    .any(|operand| operand.contains(&method) && operand.trim_end().ends_with(')'))
            }));
    let pinned_literal_names_the_line = || {
        compares_the_call
            && chain.hops.iter().enumerate().all(|(step, hop)| {
                hop_callee(chain, &owner.name, step)
                    .is_some_and(|callee| body_is_the_call(&hop.caller.body, callee))
            })
            && !assertion_text.trim_start().starts_with("assert_ne")
            && super::reveal::equality_operands(assertion_text).is_some_and(|operands| {
                operands
                    .iter()
                    .any(|operand| super::owner_result_comes_from_line(owner, line, operand))
            })
    };
    if pinned_literal_names_the_line() {
        return true;
    }
    let arguments = forwarded_arguments(&owner.name, chain, arguments.unwrap_or_default());
    super::owner_call_surely_reaches_line(owner, line, test, &arguments, index)
}

/// Whether the changed line and `assertion_text` share a name, and the
/// owner's body spells every shared name on another line too.
fn shared_names_are_spelled_elsewhere(
    owner: &FunctionSummary,
    line: usize,
    assertion_text: &str,
) -> bool {
    fn names(text: &str) -> impl Iterator<Item = &str> {
        const KEYWORDS: [&str; 12] = [
            "as", "crate", "else", "false", "if", "let", "match", "mut", "return", "self", "super",
            "true",
        ];
        text.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .filter(|word| {
                word.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
                    && !KEYWORDS.contains(word)
            })
    }
    let code = crate::analysis::extract::mask_comments_and_strings(&owner.body);
    let assertion = crate::analysis::extract::mask_comments_and_strings(assertion_text);
    let offset = line.saturating_sub(owner.start_line);
    let Some(changed) = code.lines().nth(offset) else {
        return false;
    };
    let mut in_body = false;
    let mut elsewhere = std::collections::BTreeSet::new();
    for (index, text) in code.lines().enumerate() {
        // The signature names types and parameters, not what an exit yields.
        let text = if in_body {
            text
        } else if let Some((_, body)) = text.split_once('{') {
            in_body = true;
            body
        } else {
            continue;
        };
        if index != offset {
            elsewhere.extend(names(text));
        }
    }
    let asserted: std::collections::BTreeSet<&str> = names(&assertion).collect();
    let mut shared = names(changed)
        .filter(|name| asserted.contains(name))
        .peekable();
    shared.peek().is_some() && shared.all(|name| elsewhere.contains(name))
}

/// #23808: whether a name `assertion_text` shares with the changed line may
/// confirm that the assertion observes the line: the line is no early `return`,
/// a shared name only that line spells, every returning call of the owner runs
/// it, or the assertion's call of the owner, or of a wrapper on the
/// chain, is shown to run it ([`chain_entry_call_runs_line`]).
pub(in crate::analysis) fn token_match_shows_line(
    owner: &FunctionSummary,
    line: usize,
    chain: Option<&HelperChain>,
    (test, assertion_text): (&crate::analysis::facts::TestSummary, &str),
    index: &RustIndex,
) -> bool {
    if super::owner_line_is_unconditional(owner, line) && !owner_macro_may_be_rebound(owner, index)
    {
        return true;
    }
    // Only an equality assertion on an early `return` is judged (a `matches!`
    // witness keeps the match), and only when the shared names also
    // occur elsewhere: a name only that line spells tells it apart from the
    // owner's other exits.
    if super::reveal::equality_operands(assertion_text).is_none()
        || !super::owner_line_is_in_return(owner, line)
        || !shared_names_are_spelled_elsewhere(owner, line, assertion_text)
    {
        return true;
    }
    let hops = chain.map_or(&[][..], |chain| chain.hops.as_slice());
    (0..=hops.len()).any(|length| {
        let chain = HelperChain {
            hops: hops[..length].to_vec(),
            stop_above: None,
        };
        let entry = chain.hops.last().map_or(owner, |hop| &hop.caller);
        let qualified = super::own_crate_qualified_owner_path(index, test, entry);
        chain_entry_call_runs_line(
            owner,
            line,
            &chain,
            (test, assertion_text),
            qualified.as_deref(),
            index,
        )
    })
}

/// Whether the owner invokes a macro this reading takes to fall through but
/// that may be another one: a bare name the workspace defines itself
/// (`macro_rules! debug`) or the owner's file imports from elsewhere (also
/// through a `std`, `core`, `log` or `tracing` that the workspace binds to
/// something of its own), or a path whose first segment it binds so.
/// Also a name written apart from its `!`, which [`super::line_reach`] does
/// not see. Such a macro may leave the owner.
fn owner_macro_may_be_rebound(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let Some(invoked) = super::owner_invoked_macros(&owner.body) else {
        return true;
    };
    let is_trusted = |name: &str| {
        super::PLAIN_MACROS.contains(&name) || super::is_falls_through_macro_name(name)
    };
    if invoked
        .iter()
        .any(|call| call.spaced && !super::PLAIN_MACROS.contains(&call.name.as_str()))
    {
        return true;
    }
    let mut bare = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for call in invoked.iter().filter(|call| is_trusted(&call.name)) {
        match call.qualifier.as_str() {
            "" => {
                bare.insert(call.name.as_str());
            }
            "std::" | "core::" | "alloc::" | "log::" | "tracing::" => {
                roots.insert(call.qualifier.trim_end_matches(':'));
            }
            _ => return true,
        }
    }
    // Whether the crate name `root` may mean something of the workspace's own
    // where the owner writes it; `absolute` for a leading `::`.
    let dependencies = index.member_crates.foreign_dependency_names(&owner.file);
    let owner_source = index
        .files()
        .get(&owner.file)
        .map(|file| file.source.to_string());
    let any_file = |root: &str, binds: fn(&str, &str) -> bool| {
        index
            .files()
            .values()
            .any(|file| file.source.contains(root) && binds(&file.source, root))
    };
    let in_scope = |root: &str| {
        let binding = owner_source
            .as_deref()
            .and_then(|source| super::owner_module_binding(source, owner, root));
        // Edition 2015 reads a `use` path from the crate root, and an owner
        // not found in its file has no scope to read.
        match binding {
            Some(binding) if dependencies.extern_prelude_paths => {
                binding.direct || (binding.glob && any_file(root, super::file_rebinds_crate_name))
            }
            _ => any_file(root, super::file_rebinds_crate_name),
        }
    };
    let rebound = |root: &str, absolute: bool| {
        index.workspace_member_crates().contains(root)
            || (dependencies.declared.contains(root) && !dependencies.foreign.contains(root))
            || any_file(root, super::file_renames_extern_crate)
            || ((!absolute || !dependencies.extern_prelude_paths) && in_scope(root))
    };
    if roots.iter().any(|root| rebound(root, false)) {
        return true;
    }
    if bare.is_empty() {
        return false;
    }
    let defines_a_macro = index
        .files()
        .values()
        .any(|file| file.source.contains("macro_rules"));
    let defined = if defines_a_macro {
        super::owner_pin::macro_rules_names(index)
    } else {
        BTreeSet::new()
    };
    // `r#name` and `name` are one name.
    let imports: Vec<(String, Option<String>)> = owner_source
        .as_deref()
        .map(super::reveal::flattened_use_paths)
        .unwrap_or_default()
        .into_iter()
        .map(|import| {
            (
                import.path.replace("r#", ""),
                import.alias.map(|alias| alias.replace("r#", "")),
            )
        })
        .collect();
    // Whether the owner's module itself binds `root`; no glob or item macro.
    let binds_locally = |root: &str| {
        let binding = owner_source
            .as_deref()
            .and_then(|source| super::owner_module_binding(source, owner, root));
        match binding {
            Some(binding) if dependencies.extern_prelude_paths => binding.direct,
            _ => any_file(root, super::file_rebinds_crate_name),
        }
    };
    let owner_names = |name: &str| {
        owner_source
            .as_deref()
            .and_then(|source| super::owner_module_binding(source, owner, name))
            .is_some_and(|binding| binding.used.iter().any(|used| used == name))
    };
    bare.into_iter().any(|name| {
        let binds_it = |(path, alias): &(String, Option<String>)| {
            alias.as_deref().or(path.rsplit("::").next()) == Some(name)
        };
        let local_root = |path: &str| {
            let absolute = path.starts_with("::");
            let path = path.trim_start_matches("::");
            let path = path.strip_prefix("self::").unwrap_or(path);
            (absolute, path.split("::").next().unwrap_or("").to_string())
        };
        defined.contains(name)
            || imports.iter().filter(|import| binds_it(import)).any(|(path, _)| {
                let (absolute, root) = local_root(path);
                !matches!(root.as_str(), "std" | "core" | "log" | "tracing")
                    || rebound(&root, absolute)
            })
            // A glob of something the owner's scope binds may bring the name
            // when no `use` the owner surely sees names it.
            || (!owner_names(name)
                && imports.iter().any(|(path, _)| {
                    let (absolute, root) = local_root(path);
                    path.ends_with('*') && !absolute && binds_locally(&root)
                }))
    })
}

/// Whether the body of `caller_body` is one call of `callee` and nothing
/// else, so the caller returns the callee's result as it is.
fn body_is_the_call(caller_body: &str, callee: &str) -> bool {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast;
    let Some(body) = crate::analysis::syntax::parse_clean_source_file(caller_body)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|function| function.body())
    else {
        return false;
    };
    let name = match body.tail_expr() {
        Some(ast::Expr::CallExpr(call)) => match call.expr() {
            Some(ast::Expr::PathExpr(path)) => path
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref()),
            _ => None,
        },
        Some(ast::Expr::MethodCallExpr(call)) => call.name_ref(),
        _ => None,
    };
    body.statements().next().is_none() && name.is_some_and(|name| name.text() == callee)
}

/// The arguments the chain passes to the owner when the entry is called with
/// `arguments`: a hop whose whole body is one expression hands on a parameter
/// it names bare, and a literal it writes. Any other argument is `None`, and
/// so is every argument past a hop that is not read.
fn forwarded_arguments(
    owner_name: &str,
    chain: &HelperChain,
    arguments: Vec<String>,
) -> Vec<Option<String>> {
    let mut values: Vec<Option<String>> = arguments.into_iter().map(Some).collect();
    for (step, hop) in chain.hops.iter().enumerate().rev() {
        values = hop_callee(chain, owner_name, step)
            .and_then(|callee| hop_arguments(&hop.caller.body, callee, &values))
            .unwrap_or_default();
    }
    values
}

/// The arguments of the one call of `callee` in `caller_body`, a function
/// whose body is a single tail expression, when its parameters hold `values`.
fn hop_arguments(
    caller_body: &str,
    callee: &str,
    values: &[Option<String>],
) -> Option<Vec<Option<String>>> {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast::{self, HasArgList, HasName};
    let parse = crate::analysis::syntax::parse_clean_source_file(caller_body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let parameters: Vec<Option<String>> = function
        .param_list()?
        .params()
        .map(|param| match param.pat() {
            Some(ast::Pat::IdentPat(ident)) => ident.name().map(|name| name.text().to_string()),
            _ => None,
        })
        .collect();
    let mut calls = body.syntax().descendants().filter_map(|node| {
        if let Some(call) = ast::CallExpr::cast(node.clone()) {
            let ast::Expr::PathExpr(path) = call.expr()? else {
                return None;
            };
            let name = path.path()?.segment()?.name_ref()?;
            (name.text() == callee).then(|| call.arg_list())?
        } else {
            let call = ast::MethodCallExpr::cast(node)?;
            (call.name_ref()?.text() == callee).then(|| call.arg_list())?
        }
    });
    let (arguments, None) = (calls.next()?, calls.next()) else {
        return None;
    };
    Some(
        arguments
            .args()
            .map(|argument| {
                let text = argument.syntax().text().to_string();
                match parameters
                    .iter()
                    .position(|name| name.as_deref() == Some(text.as_str()))
                {
                    Some(at) => values.get(at).cloned().flatten(),
                    None => strict_literal(&text),
                }
            })
            .collect(),
    )
}

/// Whether `operand` is exactly one direct call of `name` (`entry(1)`),
/// after optional grouping parens and `&`: no path qualifier, receiver,
/// operator or trailing projection.
fn operand_is_exact_call(operand: &str, name: &str) -> bool {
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
    index: &RustIndex,
) -> bool {
    let hops = observed_hops(chain, related_tests);
    if !caller_oracles_are_all_weak(owner, hops, related_tests, index) {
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
    index: &RustIndex,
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
                        returns_unshadowed_std_scalar_or_string(callee, index)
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

/// [`returns_std_scalar_or_string`] for an indexed function, failing closed
/// when the matched std name is shadowed in scope (#7666). The return type is
/// compared as text, so `type String = Mode;`, a `struct`/`enum`/`union`
/// named like it in the workspace (or a `type $n` / `struct $n` generated by
/// any macro body), `use crate::m::Mode as String;` / `use crate::x::String;`,
/// a glob that may bring it in, or a generic parameter of the callee (or its
/// enclosing `impl`) named like it would pass a user type with a deciding
/// `Display`, `Clone`, `From` or `Add` impl as std. A `use` of the real std
/// item (`use std::string::String;`) and a glob from `std`/`core`/`alloc` are
/// not shadows. An explicit `std::` / `::std::` / `alloc::` path names the std
/// item itself and passes unless its root segment is rebound in the file.
fn returns_unshadowed_std_scalar_or_string(function: &FunctionSummary, index: &RustIndex) -> bool {
    if !returns_std_scalar_or_string(&function.body) {
        return false;
    }
    let Some(returned) = super::owner_pin::declared_return_type(&function.body) else {
        return false;
    };
    let returned: String = returned.chars().filter(|ch| !ch.is_whitespace()).collect();
    let Some(file) = index.files().get(&function.file) else {
        return false;
    };
    if super::owner_pin::workspace_type_name_count(MACRO_ITEM_NAME, index) != 0 {
        return false;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&file.source);
    // Unreadable enclosing scopes or generic lists could hide an `impl<String>`
    // or `fn f<String>` parameter, so they fail closed.
    let Some(scopes) = scopes_enclosing_fn(&masked, function.start_line, &function.name) else {
        return false;
    };
    let Some(mut generics) = generic_param_names(&function.body) else {
        return false;
    };
    for scope in &scopes {
        if let BlockScope::Impl(header) | BlockScope::Trait(_, header) = scope {
            let Some(names) = generic_param_names(&format!("{header} {{}}")) else {
                return false;
            };
            generics.extend(names);
        }
    }
    let generic_shadows = |name: &str| generics.iter().any(|param| param == name);
    let bound_in_file = |name: &str| {
        super::owner_pin::workspace_type_name_count(name, index) != 0
            || file_use_binds_name(&file.source, name, index)
            || generic_shadows(name)
    };
    let root_rebound = |root: &str| {
        super::owner_pin::workspace_type_name_count(root, index) != 0
            || std_root_rebound(&file.source, &masked)
            || (file_has_local_glob(&file.source) && workspace_rebinds_std_root(index))
            || file_declares_module(&masked, root)
    };
    if let Some(path) = returned.strip_prefix("::") {
        // A leading `::` is the extern prelude: only a crate named `std`.
        return path.split("::").next().is_some_and(|root| {
            matches!(root, "std" | "alloc")
                && !file_declares_module(&masked, root)
                && !extern_crate_rebinds_std_root(&masked)
        });
    }
    if returned.contains("::") {
        return returned
            .split("::")
            .next()
            .is_some_and(|root| matches!(root, "std" | "alloc") && !root_rebound(root));
    }
    // `&str` and `&'static str` name `str`, which `type str = Mode;` rebinds.
    let core = returned.trim_start_matches('&');
    let core = core.strip_prefix("'static").unwrap_or(core);
    !bound_in_file(core)
}

/// The name under which [`super::owner_pin::workspace_type_name_count`]
/// counts macro-generated item names (`type $n = ..;`, `struct $n;`): the
/// generated name is unknown, so any such item fails the std rule closed.
const MACRO_ITEM_NAME: &str = "$";

/// The roots of std paths.
const STD_ROOTS: [&str; 3] = ["std", "core", "alloc"];

/// The names of the type parameters declared on the first `fn` / `impl` / `trait` item
/// of `text` (`fn mode<String: From<Mode>>()` -> `String`); `None` when `text`
/// does not parse cleanly, so its parameters cannot be read.
fn generic_param_names(text: &str) -> Option<Vec<String>> {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast::{self, HasGenericParams, HasName};
    let parse = crate::analysis::syntax::parse_clean_source_file(text)?;
    let tree = parse.tree();
    let list = tree.syntax().children().find_map(|node| {
        ast::Fn::cast(node.clone())
            .and_then(|function| function.generic_param_list())
            .or_else(|| ast::Impl::cast(node.clone()).and_then(|item| item.generic_param_list()))
            .or_else(|| ast::Trait::cast(node).and_then(|item| item.generic_param_list()))
    });
    Some(
        list.into_iter()
            .flat_map(|list| list.generic_params().collect::<Vec<_>>())
            .filter_map(|param| match param {
                ast::GenericParam::TypeParam(param) => {
                    param.name().map(|name| name.text().to_string())
                }
                ast::GenericParam::ConstParam(param) => {
                    param.name().map(|name| name.text().to_string())
                }
                ast::GenericParam::LifetimeParam(_) => None,
            })
            .collect(),
    )
}

/// Whether an `extern crate X as std;` (or `core`/`alloc`) in `masked`
/// renames another crate to a std root name.
fn extern_crate_rebinds_std_root(masked: &str) -> bool {
    super::owner_pin::whole_word_offsets(masked, "extern")
        .into_iter()
        .any(|offset| {
            let statement = masked[offset + "extern".len()..]
                .split(';')
                .next()
                .unwrap_or("");
            let words: Vec<&str> = statement.split_whitespace().collect();
            matches!(words.as_slice(), ["crate", krate, "as", alias, ..]
                if STD_ROOTS.contains(alias) && krate != alias)
        })
}

/// Whether the file rebinds `std`, `core` or `alloc` by `mod`, by a `use ..
/// as <root>` / `use x::<root>` import, or by `extern crate x as <root>`, so a
/// `std::` path or use in it may not name the real std.
fn std_root_rebound(source: &str, masked: &str) -> bool {
    let imports = super::reveal::flattened_use_paths(source);
    STD_ROOTS.iter().any(|root| {
        file_declares_module(masked, root)
            || imports.iter().any(|import| {
                import
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| import.path.rsplit("::").next().unwrap_or(""))
                    == *root
            })
    }) || extern_crate_rebinds_std_root(masked)
}

/// Whether `masked` declares a module named `name` (`mod std {..}`), which
/// would redirect a `std::` path in its scope.
fn file_declares_module(masked: &str, name: &str) -> bool {
    super::owner_pin::whole_word_offsets(masked, "mod")
        .into_iter()
        .any(|offset| {
            masked[offset + 3..]
                .trim_start()
                .strip_prefix(name)
                .is_some_and(|after| {
                    !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                })
        })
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
            | "std::string::String"
            | "::std::string::String"
            | "alloc::string::String"
            | "::alloc::string::String"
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
        && !callee.iter().any(|scope| {
            matches!(
                scope,
                BlockScope::Impl(_) | BlockScope::Trait(..) | BlockScope::Opaque(_)
            )
        })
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let Some(callee) = chain_lookup_callee(callee_name, index) else {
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
    let std_data_return =
        |function: &FunctionSummary| returns_unshadowed_std_scalar_or_string(function, index);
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
                && !index
                    .files()
                    .get(&function.file)
                    .is_some_and(|file| file_use_binds_name(&file.source, returned, index))
        })
    };
    // Uniqueness of each name is the identity check's, which callers AND in.
    chain_lookup_callee(owner_name, index).is_some_and(integer_return)
        && hops.iter().all(|hop| integer_return(&hop.caller))
}

/// What one `use` item does to a lookup of `name`.
enum UseEffect {
    /// Nothing: it binds another name, or only the real std item.
    None,
    /// It binds `name` (or may: an external glob).
    Binds,
    /// A `crate::` / `super::` / `self::` glob: it forwards only what the
    /// workspace itself defines, aliases or imports.
    LocalGlob,
}

fn use_effect(import: &super::reveal::UsePath, name: &str, std_rebound: bool) -> UseEffect {
    let path = import.path.strip_prefix("::").unwrap_or(&import.path);
    let root = path.split("::").next().unwrap_or("");
    let std_rooted = STD_ROOTS.contains(&root) && !std_rebound;
    if let Some(prefix) = path.strip_suffix("::*").or((path == "*").then_some("")) {
        let root = prefix.split("::").next().unwrap_or("");
        return if std_rooted {
            // A std glob cannot bind a user type.
            UseEffect::None
        } else if matches!(root, "crate" | "super" | "self") {
            UseEffect::LocalGlob
        } else {
            UseEffect::Binds
        };
    }
    if path.ends_with('*') {
        return UseEffect::Binds;
    }
    let last = path.rsplit("::").next().unwrap_or("");
    let bound = import.alias.as_deref().unwrap_or(last);
    if bound != name {
        return UseEffect::None;
    }
    // `use std::string::String;` names the real item (no rename elsewhere).
    if std_rooted && path.contains("::") && last == name {
        return UseEffect::None;
    }
    UseEffect::Binds
}

/// Whether some `use` item of `source` binds `name`, by path or rename
/// (`use ext::Wide as i64;`, `use ext::i64;`), or is a glob that could bring
/// such a name in (`use ext::*;`). A `use` that resolves to the real std item
/// (`use std::string::String;`, no rename, std roots not rebound) and a glob
/// from `std`/`core`/`alloc` do not bind a user type. A `crate::`, `super::`
/// or `self::` glob binds only where the workspace defines, aliases or imports
/// the name ([`workspace_may_bind_name`]); this does not resolve the glob's
/// target module, it asks the whole workspace, so it stays fail-closed.
fn file_use_binds_name(source: &str, name: &str, index: &RustIndex) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
    if extern_crate_binds_name(&masked, name) {
        return true;
    }
    let local_glob_present = file_has_local_glob(source);
    // A local glob may bring a workspace `std` (or `use x as std`) into scope
    // that this file's own text does not show.
    let std_rebound = std_root_rebound(source, &masked)
        || (local_glob_present && workspace_rebinds_std_root(index));
    for import in super::reveal::flattened_use_paths(source) {
        if matches!(use_effect(&import, name, std_rebound), UseEffect::Binds) {
            return true;
        }
    }
    // Only a local glob that may reach past this file can forward a binding
    // that this file's own `use` items and the workspace type count miss.
    local_glob_present && workspace_may_bind_name(name, index)
}

/// Whether some `use` item of `source` is a `crate::`, `super::` or `self::`
/// glob (or a bare `*`) whose target may lie outside this file, the only
/// globs whose target the file text hides. A glob made only of `self` /
/// `super` segments, written inside an inline `mod` block, that climbs no
/// higher than the inline `mod` blocks enclosing it (`mod tests { use
/// super::*; }`) names a module of this same
/// file, whose own `use` items and types the caller already reads; any other
/// local glob, or one whose enclosing modules cannot be read, may escape.
fn file_has_local_glob(source: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
    use_statement_offsets(&masked)
        .into_iter()
        .any(|(offset, statement)| {
            super::reveal::flattened_use_paths(&statement)
                .iter()
                .filter(|import| matches!(use_effect(import, "", false), UseEffect::LocalGlob))
                .any(|import| !glob_stays_in_file(&masked, offset, &import.path))
        })
}

/// Whether the local glob `path` (`super::*`, `self::*`, `super::super::*`)
/// of the `use` at byte `offset` of `masked` names a module of this file.
fn glob_stays_in_file(masked: &str, offset: usize, path: &str) -> bool {
    let Some(prefix) = path.strip_suffix("::*") else {
        return false;
    };
    let mut climbs = 0usize;
    for segment in prefix.split("::") {
        match segment {
            "self" => {}
            "super" => climbs += 1,
            _ => return false,
        }
    }
    let Some(scopes) = scopes_before(masked, offset) else {
        return false;
    };
    let depth = scopes
        .iter()
        .filter(|scope| matches!(scope, BlockScope::Module(_)))
        .count();
    // A file-level glob (depth 0) stays fail-closed: this file may be an
    // out-of-line module whose scope the file text alone does not show.
    depth > 0 && climbs <= depth
}

/// Every `use` declaration of the masked source with its byte offset, the
/// statement text running through its `;` (a raw `r#use` is not the keyword).
fn use_statement_offsets(masked: &str) -> Vec<(usize, String)> {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '#';
    super::owner_pin::whole_word_offsets(masked, "use")
        .into_iter()
        .filter(|offset| {
            !masked[..*offset].chars().next_back().is_some_and(is_word)
                && masked[offset + 3..].starts_with(char::is_whitespace)
        })
        .filter_map(|offset| {
            let end = masked[offset..].find(';')?;
            Some((offset, masked[offset..=offset + end].to_string()))
        })
        .collect()
}

/// Whether an `extern crate x as <name>;` in `masked` binds `name` (`extern
/// crate x as String;` shadows the std `String` for the whole file).
fn extern_crate_binds_name(masked: &str, name: &str) -> bool {
    super::owner_pin::whole_word_offsets(masked, "extern")
        .into_iter()
        .any(|offset| {
            let statement = masked[offset + "extern".len()..]
                .split(';')
                .next()
                .unwrap_or("");
            let words: Vec<&str> = statement.split_whitespace().collect();
            matches!(words.as_slice(), ["crate", krate, "as", alias, ..]
                if *alias == name && krate != alias)
        })
}

/// Whether any indexed file rebinds `std`, `core` or `alloc` (memoized per
/// index). A local glob may bring that binding into another file.
fn workspace_rebinds_std_root(index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .workspace_import_fact("std-root", || {
            index.files().values().any(|file| {
                let masked =
                    crate::analysis::language::mask_rust_comments_and_strings(&file.source);
                std_root_rebound(&file.source, &masked)
            })
        })
}

/// Whether anywhere in the workspace defines `name` as a type (or generates an
/// item name through a macro), or a file imports it by path or rename, or
/// glob-imports from an external crate that may export it. Memoized per
/// (index, name): the import scan masks and flattens every indexed file.
fn workspace_may_bind_name(name: &str, index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .workspace_import_fact(&format!("bind:{name}"), || {
            workspace_may_bind_name_uncached(name, index)
        })
}

fn workspace_may_bind_name_uncached(name: &str, index: &RustIndex) -> bool {
    super::owner_pin::workspace_type_name_count(name, index) != 0
        || super::owner_pin::workspace_type_name_count(MACRO_ITEM_NAME, index) != 0
        || index.files().values().any(|file| {
            let masked = crate::analysis::language::mask_rust_comments_and_strings(&file.source);
            let std_rebound = std_root_rebound(&file.source, &masked);
            extern_crate_binds_name(&masked, name)
                || super::reveal::flattened_use_paths(&file.source)
                    .iter()
                    .any(|import| matches!(use_effect(import, name, std_rebound), UseEffect::Binds))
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
            // #8999: a module-qualified hop forwards only through the
            // qualifier its route resolved (#11401 crate name, #5330 own
            // module path); any other qualified hop has no forwarding proof.
            // #9329: a method hop never forwards: its caller makes a
            // receiver call whose result no tail-forwarding rule reads.
            let callee = match step.checked_sub(1) {
                None => owner_name,
                Some(below) => match hops.get(below) {
                    Some(lower) => lower.caller.name.as_str(),
                    None => return false,
                },
            };
            let own_module = qualified_hop::own_module_qualifier(hop, callee);
            let qualifier = hop.crate_qualifier.as_deref().or(own_module.as_deref());
            // #5330: a method delegating to the free function of its own
            // name carries reach only. Test calls of that name are read by
            // name in places that cannot tell the two apart, so no result is
            // credited through it.
            if hop.reach_only()
                || (hop.module_qualified && qualifier.is_none())
                || (hop.module_qualified && hop.caller.name == callee)
                || hop.receiver.is_some()
            {
                return false;
            }
            caller_tail_forwards_call(
                &hop.caller,
                callee,
                &hop.call_text,
                &hop.diverging_handlers,
                integer_offset,
                qualifier,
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
fn transparent_macro_name_rebound(caller_body: &str, index: &RustIndex) -> bool {
    transparent_macro_name_rebound_for(caller_body, index, None)
}

/// [`transparent_macro_name_rebound`] read only over the files that can be
/// compiled into a crate with `caller_file` (#19134), by
/// [`call_identity::crate_mates`](super::call_identity::crate_mates). A
/// `macro_rules!`, an import or an item-position macro in another target
/// (`criterion_group!` in `benches/`, `fuzz_target!`) cannot bind a name in
/// the caller's crate: textual macro scope ends at the crate, and a path or
/// `#[macro_use]` route into the caller's crate is itself a binding site in
/// one of its files. With no file, or when the caller's crate cannot be
/// bounded, every indexed file is read.
fn transparent_macro_name_rebound_for(
    caller_body: &str,
    index: &RustIndex,
    caller_file: Option<&std::path::Path>,
) -> bool {
    let mates = caller_file.and_then(|file| super::call_identity::crate_mates(index, file));
    let in_scope = |path: &std::path::Path| mates.as_ref().is_none_or(|mates| mates.contains(path));
    let names: Vec<&str> = TRANSPARENT_STD_MACROS
        .iter()
        .copied()
        .filter(|name| {
            // A body-scoped name joins only for a caller that invokes it
            // bare, by the invocation reading the hop check uses: only a bare
            // invocation reads the scan, and the word in a string or comment
            // (`println!("anyhow error")`) or a qualified path invokes
            // nothing the scan could rebind (#16388, #16420).
            !BODY_SCOPED_TRANSPARENT_MACROS.contains(name) || invokes_bare_macro(caller_body, name)
        })
        .collect();
    if !caller_body.contains('!') {
        return false;
    }
    // The scan below reads the body only through `names`, and re-parses every
    // candidate file, so each (names, crate) pair is answered once per index.
    // Without this, one check parsed the workspace again for every hop of
    // every finding's chain (#13577).
    let scope = mates
        .as_ref()
        .map_or_else(|| "every file".to_string(), |mates| mates.memo_key());
    let key = format!("macro-rebound:{}:{scope}", names.join(","));
    index.call_identity_memos.workspace_import_fact(&key, || {
        transparent_macro_name_rebound_uncached(&names, index, &in_scope)
    })
}

/// [`transparent_macro_name_rebound_for`]'s scan: whether a file `in_scope`
/// binds one of `names`.
fn transparent_macro_name_rebound_uncached(
    names: &[&str],
    index: &RustIndex,
    in_scope: &dyn Fn(&std::path::Path) -> bool,
) -> bool {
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
        if !in_scope(path)
            || !may_bind_any(&file, names)
            || sites(&file, path, names, names).is_empty()
        {
            return false;
        }
        let bound: &BTreeSet<String> = bound_anywhere.get_or_init(|| {
            let candidates: Vec<_> = index
                .files()
                .iter()
                .filter(|(other_path, other)| in_scope(other_path) && may_bind_any(other, &extra))
                .collect();
            // A worker reads manifests through the caller's committed text.
            let overlay = crate::analysis::committed_source::current_overlay();
            super::owner_pin::map_scans(&candidates, |(other_path, other)| {
                crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                    sites(other, other_path, &extra, &extra)
                })
            })
            .into_iter()
            .flatten()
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

/// Method-entry reach permits only evaluated assertion/collection macros.
/// Forwarding-transparent macros such as `matches!` can bind caller patterns,
/// and `stringify!` never evaluates its tokens, so they establish no entry.
pub(super) fn body_has_unresolved_macro_bindings(
    body: &str,
    file: &std::path::Path,
    index: &RustIndex,
) -> bool {
    macro_invocation_is_unestablished(
        body,
        transparent_macro_name_rebound_for(body, index, Some(file)),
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
fn caller_invokes_opaque_macro(body: &str, transparent_macros_rebound: bool) -> bool {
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
                    && head.chars().all(|c| {
                        crate::analysis::name_letter::is_settled_name_letter(c)
                            || c == '_'
                            || c == ':'
                    })
                    && head
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphabetic() || c == '_');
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
pub(super) fn file_rebinds_prelude_name(source: &str, name: &str) -> bool {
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
    /// A `trait` item head, kept for its generic parameter list (the brace
    /// offset keeps two traits with one header from comparing equal).
    Trait(usize, String),
    Opaque(usize),
}

/// The block scopes enclosing the `fn <name>` item declared on 1-based `line`
/// of the masked `source`, outermost first. `None` when the item cannot be
/// located on that line or the braces do not balance.
fn scopes_enclosing_fn(masked: &str, line: usize, name: &str) -> Option<Vec<BlockScope>> {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        Some("trait") => BlockScope::Trait(brace_at, rest.to_string()),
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    qualifier: Option<&str>,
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
    // #5330: an own-module qualified hop passes its resolved qualifier here
    // under the same rule; its route admits only the qualified spelling.
    if let Some(qualifier) = qualifier {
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
        !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && !after.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && !after.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    })
}

/// `chain` with the delegation above its top function: the one inherent
/// method of that function's own name, which the name-keyed walk cannot
/// climb (`qualified_hop::namesake_method_delegation`, #5330). `None` when
/// there is no such edge. The classifier reads this only when `chain` relates
/// no test that reaches `owner`.
pub(in crate::analysis) fn namesake_delegation_chain(
    chain: &HelperChain,
    owner: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
) -> Option<HelperChain> {
    if !workspace_complete || chain.hops.len() >= MAX_HELPER_HOPS {
        return None;
    }
    let top = chain.hops.last().map_or(owner, |hop| &hop.caller);
    let delegation = qualified_hop::namesake_method_delegation(top, index)?;
    let mut hops = chain.hops.clone();
    hops.push(delegation);
    Some(HelperChain {
        hops,
        stop_above: None,
    })
}

#[cfg(test)]
mod tests;
