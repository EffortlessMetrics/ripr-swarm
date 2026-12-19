//! RIPR-SPEC-0240: unknown, not a gap.
//!
//! A `reachable_unrevealed` finding says the tests that reach a change do
//! not check it. ripr may make that claim only when the failing step was
//! established from evidence it could read. When every related `assert_eq!`
//! was refused because of a limit in ripr's own reading (an unparsed or
//! unplaced file, an unidentified test, a feature `cfg`, a binding that only
//! may rebind the macro), the finding becomes `static_unknown` with a named
//! `static_limit_kind`, so no renderer, gate, or repair route treats an
//! analyzer blind spot as a missing test.
//!
//! A refusal for a shape that can keep the assertion from running (a branch,
//! a closure, an opaque macro, a gated module, a real rebinding) keeps the
//! gap: runtime controls in `tests/owner_pin_execution.rs` prove those gaps.
//!
//! This is the single owner of that decision for Rust findings. It runs after
//! every other limit post-pass and never upgrades a class: it only withholds a
//! gap, which keeps the actionability flip fail-closed.

use super::decision::confidence_score;
use super::reveal::ASSERTION_CONTEXT_UNESTABLISHED;
use crate::analysis::facts::{FunctionContainer, OracleFact, TestFact, cfg_predicates};
use crate::analysis::rust_index::RustIndex;
use crate::domain::*;

/// Classifier-to-post-pass marker: every refused related `assert_eq!` was
/// refused for an analyzer limit. The post-pass removes it from the finding.
pub(in crate::analysis) const REFUSALS_ARE_ANALYZER_LIMITS: &str =
    "gap_admission: every refused related assertion rests on an analyzer limit";

/// Classifier-to-post-pass marker (#5431): a weaker oracle was admitted
/// beside a refused `assert_eq!` that calls the owner, and every such
/// refusal rests on an analyzer limit.
pub(in crate::analysis) const MIXED_REFUSAL_IS_ANALYZER_LIMIT: &str = "gap_admission: an owner-calling assertion was refused for an analyzer limit beside an admitted weaker oracle";

const LIMIT: StaticLimitKind = StaticLimitKind::RustAssertionContextUnresolved;
const JUDGED_TEST_LIMIT: usize = 3;

/// A test can assert the concrete error from the previous spelling while
/// the changed return names an associated type. Its presence under the owner's
/// unresolved configuration establishes neither its execution nor a missing pin.
pub(in crate::analysis) fn withhold_configured_error_projection_gap(
    finding: &mut Finding,
    context: &super::ProbeContext<'_>,
) {
    use super::owner_pin::OwnerPinSyntax;
    use crate::analysis::facts::FunctionImplContext;

    if finding.class != ExposureClass::WeaklyExposed
        || finding.static_limit_kind.is_some()
        || !matches!(
            finding.probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        )
    {
        return;
    }
    let probe = context.probe;
    let Some(owner) = context.owner_fn else {
        return;
    };
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return;
    };
    let Some(after) = super::exact_error_variant(&probe.expression) else {
        return;
    };
    let Some((projection, variant)) = after.rsplit_once("::") else {
        return;
    };
    if !projection
        .strip_prefix("Self::")
        .is_some_and(|name| !name.is_empty() && !name.contains("::"))
    {
        return;
    }
    let Some(before) = probe.before.as_deref().and_then(super::exact_error_variant) else {
        return;
    };
    if before == after
        || before
            .rsplit_once("::")
            .is_none_or(|(_, leaf)| leaf != variant)
    {
        return;
    }

    let parameters = super::activation::call_parameter_names(owner);
    let [parameter] = parameters.as_slice() else {
        return;
    };
    let Some(guard) = error_return_entry_guard(context.index, owner, probe, parameter) else {
        return;
    };
    let callee = format!("{self_type}::{}", owner.name);
    let fallback = OwnerPinSyntax::default();
    let syntax = context.owner_pin_syntax.unwrap_or(&fallback);
    for (test, relation) in &context.related_tests {
        if *relation != RelationReason::DirectOwnerCall
            || test.file != owner.file
            || is_ignored(test)
            || !super::refusal_miss::test_shares_owner_cfg_gates(
                context,
                test,
                &context.refusal_memo,
            )
        {
            continue;
        }
        if !test.assertions.iter().any(|assertion| {
            assertion.kind == OracleKind::ExactErrorVariant
                && OwnerPinSyntax::assertion_macro_name(&assertion.text).as_deref()
                    == Some("assert_eq")
                && compares_unwrapped_owner_error(
                    &assertion.text,
                    &callee,
                    &before,
                    parameter,
                    guard,
                )
                && syntax
                    .equality_assertion_refusal(probe, Some(owner), test, assertion, context.index)
                    .is_none_or(|refusal| {
                        super::refusal_miss::assertion_refusal_counts_as_analyzer_limit(
                            context, test, &refusal,
                        )
                    })
        }) {
            continue;
        }
        withhold_gap(
            finding,
            StaticLimitKind::RustAssertionContextUnresolved,
            "whether the configured test executes the exact associated error return",
            format!(
                "Verify that `{}` runs with the matching configuration and observes the changed error return.",
                test.name
            ),
            std::slice::from_ref(&test.name),
        );
        return;
    }
}

/// Accept only a first guard at function entry, optionally following the
/// input's byte-view conversion. Earlier statements may change its value
/// or prevent entry. The selected return must be the guard's first statement.
fn error_return_entry_guard<'a>(
    index: &RustIndex,
    owner: &'a crate::analysis::facts::FunctionSummary,
    probe: &Probe,
    parameter: &str,
) -> Option<&'a str> {
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    let mut lines = owner.body.lines().take(offset);
    let signature = lines.next()?.trim_end();
    if !signature.ends_with('{') {
        return None;
    }
    let mut body = lines.map(str::trim).filter(|line| !line.is_empty());
    let mut guard = body.next()?;
    if guard == format!("let {parameter} = {parameter}.as_ref();") {
        if !standard_literal_byte_view(index, owner, signature, parameter) {
            return None;
        }
        guard = body.next()?;
    }
    if body.next().is_some() {
        return None;
    }
    guard.strip_prefix("if ")?.strip_suffix('{').map(str::trim)
}

/// The standard prelude implementation of AsRef<[u8]> for a string
/// literal preserves its byte length. A local trait or import may supply a
/// different conversion. Restrict this reading to an unshadowed crate-root
/// method with a single generic parameter constrained to that exact view.
fn standard_literal_byte_view(
    index: &RustIndex,
    owner: &crate::analysis::facts::FunctionSummary,
    signature: &str,
    parameter: &str,
) -> bool {
    use ra_ap_syntax::{
        AstNode, ast,
        ast::{HasAttrs, HasModuleItem},
    };
    if owner.file != std::path::Path::new("src/lib.rs") {
        return false;
    }
    let Some((_, bounds)) = signature.split_once(&format!("fn {}<", owner.name)) else {
        return false;
    };
    let Some((generic, tail)) = bounds.split_once(": AsRef<[u8]>>(") else {
        return false;
    };
    if !tail.starts_with(&format!("{parameter}: {generic})")) {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, &owner.file) else {
        return false;
    };
    let Some(tree) = snapshot.tree() else {
        return false;
    };
    let Some(scopes) = snapshot.owner_name_scopes(owner) else {
        return false;
    };
    let removes_prelude = tree.attrs().any(|attr| {
        attr.skip_cfg_attrs().iter().any(|meta| {
            matches!(
                meta.simple_name().as_deref(),
                Some("no_implicit_prelude" | "no_core")
            ) && !meta
                .syntax()
                .ancestors()
                .filter_map(ast::CfgAttrMeta::cast)
                .any(|gate| {
                    gate.cfg_predicate().is_some_and(|predicate| {
                        cfg_predicates::attribute_test_build_availability(&format!(
                            "#[cfg({predicate})]"
                        )) == Some(false)
                    })
                })
        })
    });
    if removes_prelude
        || scopes.scopes.iter().any(|scope| {
            !scope.modules.is_empty()
                || !scope.globs.is_empty()
                || scope.block_globs
                || ["AsRef", "u8"].iter().any(|name| {
                    scope.defines.contains(*name)
                        || scope.block_binds(name)
                        || scope.imports_of(name).next().is_some()
                })
        })
    {
        return false;
    }
    !tree
        .items()
        .any(|item| matches!(item, ast::Item::MacroCall(_)))
}

fn compares_unwrapped_owner_error(
    text: &str,
    callee: &str,
    expected_variant: &str,
    parameter: &str,
    guard: &str,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasArgList};
    let Some([left, right]) = super::assertion_comparison_operands(text) else {
        return false;
    };
    [(left, right), (right, left)]
        .iter()
        .any(|(actual, expected)| {
            if expected.trim() != expected_variant {
                return false;
            }
            let Some(ast::Expr::MethodCallExpr(read)) =
                super::owner_value_sink::parse_expression(actual)
            else {
                return false;
            };
            if read
                .name_ref()
                .is_none_or(|name| name.text() != "unwrap_err")
                || read
                    .arg_list()
                    .is_none_or(|args| args.args().next().is_some())
            {
                return false;
            }
            let Some(ast::Expr::CallExpr(call)) = read.receiver() else {
                return false;
            };
            if call
                .expr()
                .is_none_or(|expr| expr.syntax().text() != callee)
            {
                return false;
            }
            let Some(arguments) = call.arg_list() else {
                return false;
            };
            let mut args = arguments.args();
            let Some(ast::Expr::Literal(literal)) = args.next() else {
                return false;
            };
            let inputs = super::value_transfer::ExactInputs::from([(
                parameter.to_owned(),
                literal.syntax().text().to_string(),
            )]);
            args.next().is_none()
                && super::match_transfer::evaluate_guard(guard, &inputs) == Some(true)
        })
}

/// Withhold a Rust gap whose evidence rests on an analyzer limit. Returns
/// `true` when the finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_unsupported_gap(finding: &mut Finding) -> bool {
    let before = finding.evidence.len();
    finding
        .evidence
        .retain(|line| line != REFUSALS_ARE_ANALYZER_LIMITS);
    let marked = finding.evidence.len() != before;
    if !(marked && gap_rests_on_refusal(finding)) {
        return false;
    }
    let judged = judged_tests(finding);
    let macro_name = if finding.probe.family == ProbeFamily::MatchArm {
        "assert"
    } else {
        "assert_eq"
    };
    let first_unresolved_edge = crate::domain::assertion_not_credited_reason(&finding.evidence)
        .and_then(crate::domain::guard_refusal_limitation_edge)
        .unwrap_or_else(|| {
            format!("whether the refused related assertions run as the standard `{macro_name}!`")
        });
    withhold_gap(
        finding,
        LIMIT,
        &first_unresolved_edge,
        next_step(&judged, macro_name, finding),
        &judged,
    );
    true
}

/// #11767: a TypeScript finding that says no test reaches the change rests on
/// the workspace walk having read the tests. When discovery stopped at its
/// limit (the candidate-source cap or the total directory-entry backstop),
/// the missing test may be one the walk never reached, so the finding is
/// withheld as `static_unknown` under a limit that names both bounds.
/// A separate limit on a changed expression remains in the evidence. It
/// cannot establish that the incomplete walk found every test.
#[cfg(feature = "lang-typescript")]
pub(in crate::analysis) fn withhold_truncated_discovery_gap(
    finding: &mut Finding,
    source_cap: usize,
    entry_backstop: usize,
    cap_env: &str,
) -> bool {
    if finding.class != ExposureClass::NoStaticPath {
        return false;
    }
    let first_unresolved_edge = format!(
        "whether a test past the workspace discovery limits ({source_cap} TypeScript/JavaScript source files, {entry_backstop} directory entries) reaches the changed code"
    );
    let next_step = format!(
        "Workspace discovery stopped at its limit of {source_cap} TypeScript/JavaScript source files or {entry_backstop} directory entries in total, so a test outside the scanned portion could still reach this change. Raise {cap_env} (and RIPR_TS_MAX_WORKSPACE_READ_BYTES if the run then reports a read budget), or run ripr from a narrower root, then check again."
    );
    finding.ripr.reach = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "TypeScript workspace discovery stopped before it finished looking for tests (limit of {source_cap} source files or {entry_backstop} directory entries)"
        ),
    );
    finding.ripr.reveal.observe = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        "Tests beyond the workspace scan limit may observe this change.",
    );
    finding.ripr.reveal.discriminate = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        "Tests beyond the workspace scan limit may distinguish the changed behavior.",
    );
    finding
        .confidence_basis
        .retain(|reason| *reason != ConfidenceCap::NoRelatedTest);
    withhold_gap(
        finding,
        StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated,
        &first_unresolved_edge,
        next_step,
        &[],
    );
    true
}

/// #11985: a complete file walk is still an incomplete evidence index when
/// workspace reads refuse sources under either byte cap. Preserve findings
/// backed by observed tests and limits another producer already established.
#[cfg(any(test, feature = "lang-typescript"))]
pub(in crate::analysis) fn withhold_read_limited_workspace_gap(
    finding: &mut Finding,
    unread_sources: usize,
    file_cap: u64,
    workspace_budget: u64,
) -> bool {
    if unread_sources == 0
        || finding.class != ExposureClass::NoStaticPath
        || finding.static_limit_kind.is_some()
    {
        return false;
    }
    let first_unresolved_edge = format!(
        "whether any of {unread_sources} workspace source file(s) refused by the byte limits contains a test or call path to the changed code"
    );
    let next_step = format!(
        "Workspace reads refused {unread_sources} source file(s) under the {file_cap}-byte per-file cap or {workspace_budget}-byte total budget, so ripr cannot say no test reaches this change. Raise RIPR_TS_MAX_FILE_READ_BYTES and/or RIPR_TS_MAX_WORKSPACE_READ_BYTES, or run ripr from a narrower root, then check again."
    );
    withhold_gap(
        finding,
        StaticLimitKind::TypescriptWorkspaceReadLimited,
        &first_unresolved_edge,
        next_step,
        &[],
    );
    // The no-path confidence reason also claimed that no test reaches the
    // owner. Re-derive it for the withheld class before any output or context
    // packet consumes it; no related test or strong oracle was established.
    finding.confidence_basis = ConfidenceCap::for_preview(
        &finding.class,
        &ConfidenceBasisInputs {
            has_related_test: false,
            has_heuristic_related_test: false,
            strong_oracle_present: false,
            boundary_input_matched: true,
        },
    );
    true
}

/// #5431: a `weakly_exposed` gap asks for a stronger assertion, but a refused
/// `assert_eq!` on the owner may already be that assertion. Withhold the gap
/// when the refusal rests on an analyzer limit. Returns `true` when the
/// finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_mixed_refusal_gap(finding: &mut Finding) -> bool {
    let before = finding.evidence.len();
    finding
        .evidence
        .retain(|line| line != MIXED_REFUSAL_IS_ANALYZER_LIMIT);
    let marked = finding.evidence.len() != before;
    if !(marked
        && finding.static_limit_kind.is_none()
        && finding.class == ExposureClass::WeaklyExposed)
    {
        return false;
    }
    let judged = judged_tests(finding);
    let first_unresolved_edge =
        "whether the refused related `assert_eq!` compares the changed value exactly";
    withhold_gap(
        finding,
        LIMIT,
        first_unresolved_edge,
        next_step(&judged, "assert_eq", finding),
        &judged,
    );
    true
}

/// Rewrite a gap finding to `static_unknown` under the named `limit`:
/// rescore, record the stop reason and the limitation edges, and drop the
/// absence claims that would feed repair routes.
pub(super) fn withhold_gap(
    finding: &mut Finding,
    limit: StaticLimitKind,
    first_unresolved_edge: &str,
    next_step: String,
    judged: &[String],
) {
    let withheld_class = finding.class.as_str();
    finding.class = ExposureClass::StaticUnknown;
    // The classifier scored this finding as a gap, and a gap class earns a
    // bonus for a confident negative claim. Rescore for the class it now
    // has; `min` keeps any lower score an earlier limit pass assigned.
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    finding.static_limit_kind = Some(limit);
    if !finding
        .stop_reasons
        .contains(&StopReason::GapEvidenceUnresolved)
    {
        finding.stop_reasons.push(StopReason::GapEvidenceUnresolved);
    }
    finding.evidence.push(format!(
        "gap_withheld: {withheld_class} is not claimed; {first_unresolved_edge} ({})",
        limit.as_str()
    ));
    finding.evidence.extend([
        format!(
            "{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}{}",
            last_established_edge(finding, judged)
        ),
        format!("{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}{first_unresolved_edge}"),
        format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/classify/gap-admission"),
        format!(
            "{LIMITATION_NON_CLAIM_PREFIX}no missing test, no weak oracle, and no test adequacy is established"
        ),
    ]);
    // The absence lines ("no assertion observes ...") and the missing
    // discriminators are the unestablished claim itself. Keeping them would
    // feed repair placement and agent packets a gap this policy withheld.
    finding.missing = vec![
        limit
            .describe_for_family(&finding.probe.family)
            .into_owned(),
    ];
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = Some(next_step);
}

const LOG_LIMIT: StaticLimitKind = StaticLimitKind::RustLogCaptureUnresolved;
const LOG_FIRST_UNRESOLVED_EDGE: &str =
    "whether the captured log record carries the changed value the test asserts";
const LOG_MACROS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// #7133: withhold the gap on a changed `log::` record when a
/// related test installs a capturing logger before it calls the owner and
/// asserts exactly on a value read from that logger's store. ripr reads
/// neither the logger nor the format template, so the comparison may well
/// discriminate; it is a named limit, never credit. Only a free-function
/// owner (`owner_name`) counts: a bare `owner(` call cannot name a method.
/// Returns `true` when the finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_log_capture_gap(
    finding: &mut Finding,
    index: &RustIndex,
    owner_name: Option<&str>,
) -> bool {
    let Some(owner) = owner_name else {
        return false;
    };
    if finding.static_limit_kind.is_some()
        || finding.class != ExposureClass::WeaklyExposed
        || !matches!(
            finding.probe.family,
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion
        )
        || !is_qualified_log_macro(&finding.probe.expression)
    {
        return false;
    }
    // One string literal of the asserted operands must carry the static
    // fragments of the changed record's format template, in order, so an
    // assertion on another record of the same owner keeps this record's
    // gap. A template with no alphanumeric static text cannot be bound to
    // an assertion and keeps its gap.
    let Some(template) = log_template(&finding.probe.expression) else {
        return false;
    };
    let capturing: Vec<String> = finding
        .related_tests
        .iter()
        .filter(|related| {
            // A name-only or file-only relation does not show that the
            // test's bare `owner(` call reaches the changed owner (an
            // imported same-name function would also match).
            related.relation_reason == Some(RelationReason::DirectOwnerCall)
                && index.tests().iter().any(|test| {
                    test.name == related.name
                        && test.file == related.file
                        && test_asserts_captured_log(test, owner, index, &template)
                })
        })
        .map(|related| {
            format!(
                "`{}` ({}:{})",
                related.name,
                related.file.display().to_string().replace('\\', "/"),
                related.line
            )
        })
        .collect();
    if capturing.is_empty() {
        return false;
    }
    let next_step = format!(
        "{} installs a capturing logger and asserts on the captured records, which ripr does not resolve, so it does not report a gap. Check that the assertion compares the changed log record; add a test only if none does.",
        capturing.join(", ")
    );
    withhold_gap(
        finding,
        LOG_LIMIT,
        LOG_FIRST_UNRESOLVED_EDGE,
        next_step,
        &capturing,
    );
    true
}

/// `log::info!(..)` and the other `log` level macros, by their qualified
/// path only: a bare `info!` may be any macro. `tracing::` events reach a
/// `log` logger only through tracing's `log` feature, which ripr does not
/// read, so they keep their gap.
pub(in crate::analysis) fn is_qualified_log_macro(expression: &str) -> bool {
    let trimmed = expression.trim();
    trimmed.strip_prefix("log::").is_some_and(|rest| {
        LOG_MACROS.iter().any(|level| {
            rest.strip_prefix(level)
                .is_some_and(|after| after.trim_start().starts_with('!'))
        })
    })
}

/// Whether `test` installs a capturing logger, then calls `owner`, then
/// asserts with an exact oracle on a captured value. The install is
/// `log::set_logger(&STORE)` / `log::set_boxed_logger(STORE)` with a plain
/// binding as argument, or `let store = helper();` where `helper` is in the
/// same file, installs a logger and returns a type with a same-file
/// `impl log::Log`. The store also extends one
/// hop to a binding read from it after the owner call
/// (`let lines = logger.0.lock()..;`). Every owner call is tried, so a
/// re-call after a late capture still counts. The assertion must carry a
/// string literal and no count or status projection: `lines.len()` or
/// `installed.is_ok()` does not compare the record's text.
fn test_asserts_captured_log(
    test: &TestFact,
    owner: &str,
    index: &RustIndex,
    template: &LogTemplate,
) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let same_file = || {
        index
            .functions()
            .iter()
            .filter(|function| function.file == test.file)
    };
    let logger_types: Vec<&str> = same_file()
        .filter_map(|function| match &function.item.container {
            FunctionContainer::TraitImpl {
                trait_path,
                self_ty,
                ..
            } if matches!(trait_path.as_str(), "log::Log" | "Log") => Some(self_ty.as_str()),
            _ => None,
        })
        .collect();
    let helpers: Vec<&str> = same_file()
        .filter(|function| returns_installed_logger(function.body.as_str(), &logger_types))
        .map(|function| function.name.as_str())
        .collect();
    free_call_offsets(&masked, owner)
        .into_iter()
        .any(|call_at| captured_and_asserted_around(test, &masked, call_at, &helpers, template))
}

fn captured_and_asserted_around(
    test: &TestFact,
    masked: &str,
    call_at: usize,
    helpers: &[&str],
    template: &LogTemplate,
) -> bool {
    let call_line = test.start_line + masked[..call_at].matches('\n').count();
    let before = &masked[..call_at];
    let mut stores: Vec<String> = install_arguments(before);
    for helper in helpers {
        for at in free_call_offsets(before, helper) {
            stores.extend(let_binding_at(masked, at));
        }
    }
    if stores.is_empty() {
        return false;
    }
    // One hop: a binding read from the store after the owner call. A read
    // through a count or status projection is not the captured text, and a
    // `let` that rebinds a store's name without reading a store drops it.
    let mut read_from_store = Vec::new();
    for statement in masked[call_at..].split(';') {
        let Some(binding) = let_binding_at(statement, statement.len()) else {
            continue;
        };
        let initializer = statement.split_once('=').map_or("", |(_, rest)| rest);
        let reads_store = stores.iter().any(|store| names(initializer, store));
        stores.retain(|store| *store != binding);
        read_from_store.retain(|read| *read != binding);
        if reads_store && !has_count_or_status_projection(initializer) {
            read_from_store.push(binding);
        }
    }
    stores.extend(read_from_store);
    test.assertions.iter().any(|assertion| {
        assertion_admits_captured_log_at_call(test, assertion, call_line, &stores, template)
    })
}

/// Whether `assertion` compares a value read from a captured logger store
/// against the changed record's static template. Rule-7 exact `.any()`
/// membership uses one compared literal (#6991); whole-object equalities
/// still need two string delimiters so a diagnostic alone cannot forge a
/// record match.
fn assertion_admits_captured_log_at_call(
    _test: &TestFact,
    assertion: &OracleFact,
    call_line: usize,
    stores: &[String],
    template: &LogTemplate,
) -> bool {
    let Some(operands) = crate::analysis::extract::assertion_oracle_text(&assertion.text) else {
        return false;
    };
    let (masked_assertion, string_quotes) =
        crate::analysis::extract::mask_with_string_delimiter_quotes(&operands);
    assertion.line > call_line
        && capture_assertion_matches_template(
            assertion,
            &operands,
            &masked_assertion,
            template,
            string_quotes,
        )
        && stores.iter().any(|store| names(&masked_assertion, store))
}

fn capture_assertion_matches_template(
    assertion: &OracleFact,
    operands: &str,
    masked_assertion: &str,
    template: &LogTemplate,
    string_quotes: usize,
) -> bool {
    let exact_membership =
        crate::analysis::extract::is_exact_membership_any_assertion(&assertion.text);
    let strong_oracle = matches!(
        assertion.kind,
        OracleKind::ExactValue | OracleKind::WholeObjectEquality
    ) || exact_membership;
    if !strong_oracle {
        return false;
    }
    if !string_literal_contents(operands)
        .iter()
        .any(|literal| template.matches(literal))
    {
        return false;
    }
    let quotes_required = if exact_membership { 1 } else { 2 };
    string_quotes >= quotes_required && !has_count_or_status_projection(masked_assertion)
}

/// #6991 / #7120: the same captured-log membership shape gap admission
/// recognizes, for reveal observation confirmation on effect-family probes.
pub(in crate::analysis) fn assertion_confirms_captured_log_exact_membership<'a>(
    probe_expression: &str,
    test: &TestFact,
    assertion: &OracleFact,
    owner: impl FnOnce() -> Option<&'a str>,
    index: &RustIndex,
) -> bool {
    if !is_qualified_log_macro(probe_expression) {
        return false;
    }
    let Some(template) = log_template(probe_expression) else {
        return false;
    };
    let Some(owner) = owner() else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let same_file = || {
        index
            .functions()
            .iter()
            .filter(|function| function.file == test.file)
    };
    let logger_types: Vec<&str> = same_file()
        .filter_map(|function| match &function.item.container {
            FunctionContainer::TraitImpl {
                trait_path,
                self_ty,
                ..
            } if matches!(trait_path.as_str(), "log::Log" | "Log") => Some(self_ty.as_str()),
            _ => None,
        })
        .collect();
    let helpers: Vec<&str> = same_file()
        .filter(|function| returns_installed_logger(function.body.as_str(), &logger_types))
        .map(|function| function.name.as_str())
        .collect();
    free_call_offsets(&masked, owner)
        .into_iter()
        .any(|call_at| {
            let call_line = test.start_line + masked[..call_at].matches('\n').count();
            let before = &masked[..call_at];
            let mut stores: Vec<String> = install_arguments(before);
            for helper in &helpers {
                for at in free_call_offsets(before, helper) {
                    stores.extend(let_binding_at(&masked, at));
                }
            }
            if stores.is_empty() {
                return false;
            }
            let mut read_from_store = Vec::new();
            for statement in masked[call_at..].split(';') {
                let Some(binding) = let_binding_at(statement, statement.len()) else {
                    continue;
                };
                let initializer = statement.split_once('=').map_or("", |(_, rest)| rest);
                let reads_store = stores.iter().any(|store| names(initializer, store));
                stores.retain(|store| *store != binding);
                read_from_store.retain(|read| *read != binding);
                if reads_store && !has_count_or_status_projection(initializer) {
                    read_from_store.push(binding);
                }
            }
            stores.extend(read_from_store);
            assertion_admits_captured_log_at_call(test, assertion, call_line, &stores, &template)
        })
}

/// The values of the string literals in `code`, read by the shared lexical
/// scan so a literal inside a comment (nested block comments included) or a
/// quote in a character literal is never live. A raw literal's value is its
/// contents; a cooked literal is unescaped, and one with an escape
/// [`unescape`] does not decode is left out, and so is a `format!` /
/// `format_args!` template, whose text is not the value it produces.
fn string_literal_contents(code: &str) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(code);
    crate::analysis::extract::string_literal_spans(code)
        .into_iter()
        .filter(|(open, _, _)| !opens_format_template(masked.get(..*open).unwrap_or_default()))
        .filter_map(|(open, close, raw)| {
            let contents = &code[open + 1..close];
            if raw {
                Some(contents.to_string())
            } else {
                unescape(contents)
            }
        })
        .collect()
}

/// Whether the masked code `before` a string literal's quote ends by
/// opening a `format!` / `format_args!` call, so the literal is its
/// template (`format!(r#"..`, `format! [`, `std::format!{` included).
fn opens_format_template(before: &str) -> bool {
    let before = before.trim_end_matches('#');
    let before = before.strip_suffix('r').unwrap_or(before).trim_end();
    let Some(before) = before.strip_suffix(['(', '[', '{']) else {
        return false;
    };
    let Some(name) = before.trim_end().strip_suffix('!') else {
        return false;
    };
    let name = name.trim_end();
    name.ends_with("format") || name.ends_with("format_args")
}

/// The value of cooked string contents with the simple escapes (`\n`,
/// `\t`, `\r`, `\0`, `\\`, `\"`, `\'`) decoded. `None` for any other
/// escape (`\u{..}`, `\x..`, a line continuation), so text that is not
/// decoded is never compared.
fn unescape(contents: &str) -> Option<String> {
    let mut value = String::with_capacity(contents.len());
    let mut chars = contents.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        value.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            _ => return None,
        });
    }
    Some(value)
}

/// Whether every fragment occurs in `literal`, each after the previous one.
fn contains_in_order(literal: &str, fragments: &[String]) -> bool {
    let mut rest = literal;
    fragments.iter().all(|fragment| {
        rest.find(fragment.as_str()).is_some_and(|at| {
            rest = &rest[at + fragment.len()..];
            true
        })
    })
}

/// Projections that read a count, a status or a partial match, not the
/// captured text.
const COUNT_OR_STATUS_PROJECTIONS: [&str; 11] = [
    ".len()",
    ".is_empty()",
    ".count()",
    ".capacity()",
    ".is_ok()",
    ".is_err()",
    ".is_some()",
    ".is_none()",
    ".starts_with(",
    ".ends_with(",
    ".contains(",
];

fn has_count_or_status_projection(masked: &str) -> bool {
    COUNT_OR_STATUS_PROJECTIONS
        .iter()
        .any(|projection| masked.contains(projection))
}

/// The contents of the format-template argument of a `log::` macro call:
/// the first argument after an optional `target: <expr>,` and an optional
/// `key = value, ..;` list. Separators are found on the shared masked view,
/// so a `,` or `;` inside a comment, string or character literal never
/// counts. `None` when that argument is not a plain string literal, so the
/// record cannot be bound to a test.
fn log_template_literal(expression: &str) -> Option<&str> {
    // The arguments open right after `log::<level>!`; searching for the
    // first `!(` could land in a nested `format!(..)` when the record uses
    // `log::info! (` or brace delimiters, so anything but `(` is unbound.
    let rest = expression.trim_start().strip_prefix("log::")?;
    let after_level = LOG_MACROS
        .iter()
        .find_map(|level| rest.strip_prefix(level))?;
    let arguments = after_level
        .trim_start()
        .strip_prefix('!')?
        .trim_start()
        .strip_prefix('(')?;
    let masked = crate::analysis::extract::mask_comments_and_strings(arguments);
    let (commas, semicolons) = top_level_separators(&masked);
    let mut start = 0;
    if masked
        .trim_start()
        .strip_prefix("target")
        .is_some_and(|rest| rest.trim_start().starts_with(':'))
    {
        start = commas.first()? + 1;
    }
    if let Some(semicolon) = semicolons.iter().find(|at| **at >= start) {
        start = semicolon + 1;
    }
    // The template is the next token: only masked comments and whitespace
    // may sit between the separator and its opening quote, which also
    // rules out a raw (`r"`) or byte (`b"`) prefix.
    crate::analysis::extract::string_literal_spans(arguments)
        .into_iter()
        .find(|(quote, _, _)| *quote >= start)
        .filter(|(quote, _, _)| {
            masked
                .get(start..*quote)
                .is_some_and(|gap| gap.trim().is_empty())
        })
        .map(|(quote, close, _)| &arguments[quote + 1..close])
}

/// Byte offsets of the depth-zero `,` and `;` in `masked` macro arguments
/// (comments, strings and character literals already blanked); scanning
/// stops at the closing `)`.
fn top_level_separators(masked: &str) -> (Vec<usize>, Vec<usize>) {
    let (mut commas, mut semicolons) = (Vec::new(), Vec::new());
    let mut depth = 0usize;
    for (at, ch) in masked.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => break,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => commas.push(at),
            ';' if depth == 0 => semicolons.push(at),
            _ => {}
        }
    }
    (commas, semicolons)
}

/// The static text of a `log::` record's format template: its fragments
/// between placeholders and escapes (`"audited {}"` gives `["audited "]`),
/// and whether the template starts or ends with static text, which then
/// anchors the asserted literal (`"audited {}"` does not match
/// `"unaudited 42"`).
#[derive(Debug, PartialEq, Eq)]
struct LogTemplate {
    fragments: Vec<String>,
    anchored_start: bool,
    anchored_end: bool,
}

impl LogTemplate {
    /// Whether `literal` could be this record's text: anchored edges match
    /// exactly and the remaining fragments occur in order between them.
    fn matches(&self, literal: &str) -> bool {
        let mut body = literal;
        let mut fragments = self.fragments.as_slice();
        if self.anchored_start {
            let Some((first, rest)) = fragments.split_first() else {
                return false;
            };
            let Some(stripped) = body.strip_prefix(first.as_str()) else {
                return false;
            };
            body = stripped;
            fragments = rest;
        }
        if self.anchored_end {
            match fragments.split_last() {
                Some((last, rest)) => {
                    let Some(stripped) = body.strip_suffix(last.as_str()) else {
                        return false;
                    };
                    body = stripped;
                    fragments = rest;
                }
                // A template of static text only: the literal is that text.
                None => return body.is_empty(),
            }
        }
        contains_in_order(body, fragments)
    }
}

/// The [`LogTemplate`] of a `log::` record. `None` when the template cannot
/// be read or has no alphanumeric static text.
fn log_template(expression: &str) -> Option<LogTemplate> {
    // Compared as decoded text, so an escape is ordinary text rather than
    // a gap that could absorb another record's words.
    let template = unescape(log_template_literal(expression)?)?;
    let mut fragments = Vec::new();
    let mut current = String::new();
    let mut chars = template.chars().peekable();
    let mut arguments: Vec<String> = Vec::new();
    // `{}` takes the next positional argument, so it is named by its index.
    let mut next_positional = 0usize;
    let (mut positional, mut named) = (false, false);
    while let Some(ch) = chars.next() {
        match ch {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                current.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                current.push('}');
            }
            '{' => {
                fragments.push(std::mem::take(&mut current));
                let mut argument = String::new();
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                    argument.push(inner);
                }
                // A named or positional argument used twice (`"{0} by {0}"`)
                // ties two placeholders together, which independent gaps
                // cannot express; such a template is not bound.
                let (name, spec) = argument.split_once(':').unwrap_or((&argument, ""));
                // A width or precision taken from an argument (`{:1$}`,
                // `{:w$}`, `{:.*}`) ties placeholders the same way.
                if spec.contains(['$', '*']) {
                    return None;
                }
                let mut name = name.trim().to_string();
                if name.is_empty() {
                    name = next_positional.to_string();
                    next_positional += 1;
                }
                // A named argument also has a position (`"{} id {x}", x = v`),
                // so mixing named and positional placeholders may tie them.
                if name.parse::<usize>().is_ok() {
                    positional = true;
                } else {
                    named = true;
                }
                if (positional && named) || arguments.contains(&name) {
                    return None;
                }
                arguments.push(name);
            }
            _ => current.push(ch),
        }
    }
    fragments.push(current);
    // Any static text at an edge, whitespace included, anchors that edge.
    let anchored_start = fragments
        .first()
        .is_some_and(|fragment| !fragment.is_empty());
    let anchored_end = fragments
        .last()
        .is_some_and(|fragment| !fragment.is_empty());
    let fragments: Vec<String> = fragments
        .into_iter()
        .filter(|fragment| !fragment.is_empty())
        .collect();
    // Static text of only spaces and punctuation (`"{}: {}"`) shows up in
    // unrelated records, so it cannot bind the assertion to this record.
    fragments
        .iter()
        .any(|fragment| fragment.chars().any(char::is_alphanumeric))
        .then_some(LogTemplate {
            fragments,
            anchored_start,
            anchored_end,
        })
}

/// Plain-binding arguments of `log::set_logger(..)` /
/// `log::set_boxed_logger(..)` calls in masked `code` (`&LOGGER` names
/// `LOGGER`). The call's own result is never a store.
fn install_arguments(code: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    for install in ["log::set_logger(", "log::set_boxed_logger("] {
        for (at, call) in code.match_indices(install) {
            let argument = code[at + call.len()..]
                .split([')', ','])
                .next()
                .unwrap_or_default()
                .trim()
                .trim_start_matches('&')
                .trim();
            if is_ident(argument) {
                arguments.push(argument.to_string());
            }
        }
    }
    arguments
}

/// Whether a helper's body installs a logger through `log::`, returns that
/// binding, and has a return type naming one of `logger_types` (a same-file
/// type with an `impl log::Log`), so a `let` of its result is the capture
/// store. A helper that installs one logger but returns another value, even
/// of the same type, is not a store.
fn returns_installed_logger(body: &str, logger_types: &[&str]) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let installed = install_arguments(&masked);
    // The installed binding must be a block's tail expression (the body's,
    // or a `get_or_init(|| { .. })` closure's), so the helper hands back the
    // logger it installed rather than some other value of the same type.
    let returns_installed = masked.match_indices('}').any(|(close, _)| {
        let inner = &masked[..close];
        let tail_start = inner.rfind([';', '{', '}']).map_or(0, |index| index + 1);
        let tail = inner[tail_start..].trim().trim_start_matches('&').trim();
        installed.iter().any(|argument| argument == tail)
    });
    let signature = masked.split('{').next().unwrap_or_default();
    let Some((_, return_type)) = signature.split_once("->") else {
        return false;
    };
    returns_installed
        && logger_types.iter().any(|logger| {
            let name = logger.rsplit("::").next().unwrap_or(logger);
            names(return_type, name)
        })
}

/// Offsets of `name(` calls in masked `code` that are not method calls,
/// calls through another module's path (`other::name(`; `super::`,
/// `crate::` and `self::` still count) or part of a longer identifier.
fn free_call_offsets(code: &str, name: &str) -> Vec<usize> {
    let call = format!("{name}(");
    code.match_indices(&call)
        .filter(|(at, _)| {
            let before = &code[..*at];
            let path_prefix = before.ends_with("::")
                && !["super::", "crate::", "self::"]
                    .iter()
                    .any(|local| before.ends_with(local));
            !path_prefix
                && !code[..*at].chars().next_back().is_some_and(|before| {
                    before.is_alphanumeric() || before == '_' || before == '.'
                })
        })
        .map(|(at, _)| at)
        .collect()
}

/// The binding of the `let [mut] binding = ..` statement that contains
/// offset `at` of masked `code`.
fn let_binding_at(code: &str, at: usize) -> Option<String> {
    let before = code.get(..at)?;
    let start = before.rfind([';', '{', '}']).map_or(0, |index| index + 1);
    let statement = before[start..].trim_start();
    let rest = statement.strip_prefix("let ")?.trim_start();
    let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
    let end = rest
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let binding = &rest[..end];
    (is_ident(binding) && rest[end..].trim_start().starts_with(['=', ':']))
        .then(|| binding.to_string())
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_alphanumeric() || ch == '_')
        && text != "_"
}

fn names(text: &str, ident: &str) -> bool {
    text.match_indices(ident).any(|(at, name)| {
        let boundary = |ch: char| !(ch.is_alphanumeric() || ch == '_');
        text[..at].chars().next_back().is_none_or(boundary)
            && text[at + name.len()..].chars().next().is_none_or(boundary)
    })
}

/// Classifier-to-post-pass marker (#8600): some matched related test has a
/// line at the call-fact budget, seen before the render cap trims the rows.
/// The post-pass consumes it.
pub(in crate::analysis) const CALL_BUDGET_SATURATED: &str =
    "gap_admission: a related test line is at the call-fact budget";

/// Absence lines `missing_evidence` derives from a test's calls and inputs.
const BUDGET_ABSENCE_LINES: [&str; 4] = [
    "No relevant oracle was detected",
    "No strong discriminator was detected",
    "No exact error variant discriminator was detected",
    "No detected boundary input for the changed predicate",
];

const BUDGET_LIMIT: StaticLimitKind = StaticLimitKind::RustCallFactBudget;
const BUDGET_FIRST_UNRESOLVED_EDGE: &str =
    "whether a related test line holds more calls than the per-line call-fact budget kept";

/// #8600: `extract_call_facts` keeps at most `MAX_CALL_FACTS_PER_LINE`
/// distinct callees per source line and drops the rest without a marker. A
/// finding's negative claim (no assertion, no helper, one owner call) reads
/// the related test's calls, so a related test with a saturated line cannot
/// establish it: the dropped call may be the oracle. This is the one shared
/// owner of that decision, derived from the shared saturation predicate, so
/// no consumer re-derives it and no facts or cache schema carries a flag.
///
/// A gap class (`reachable_unrevealed`, `weakly_exposed`) becomes
/// `static_unknown`. An already-unknown class keeps its class and gains the
/// named reason. A positive (`exposed`) or `no_static_path` finding is left
/// alone: a dropped call can only remove reach, never invent a gap. Never
/// upgrades a class. Returns `true` when the finding was changed.
pub(in crate::analysis) fn withhold_call_budget_gap(
    finding: &mut Finding,
    index: &RustIndex,
) -> bool {
    // The classifier saw every matched test before the render cap trimmed the
    // rows; the marker carries that, and is always consumed.
    let before = finding.evidence.len();
    finding
        .evidence
        .retain(|line| line != CALL_BUDGET_SATURATED);
    let marked = finding.evidence.len() != before;
    if finding.static_limit_kind.is_some() {
        return false;
    }
    let is_gap = matches!(
        finding.class,
        ExposureClass::ReachableUnrevealed | ExposureClass::WeaklyExposed
    );
    let is_unknown = matches!(
        finding.class,
        ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown
    );
    if !(is_gap || is_unknown) {
        return false;
    }
    let saturated: Vec<String> = finding
        .related_tests
        .iter()
        .filter(|related| {
            index.tests().iter().any(|test| {
                test.name == related.name
                    && test.file == related.file
                    && test.start_line == related.line
                    && crate::analysis::extract::has_saturated_line(test.calls.iter())
            })
        })
        .map(|related| {
            format!(
                "`{}` ({}:{})",
                related.name,
                related.file.display().to_string().replace('\\', "/"),
                related.line
            )
        })
        .collect();
    if saturated.is_empty() && !marked {
        return false;
    }
    // A saturated test's absence rows (no call path, no assertion, no input
    // reaching the value, no observing assertion) are claims over its calls
    // or assertion helpers. `weak_assertion` and `missing_exact_assertion`
    // describe an assertion ripr did read, so they stay. Absence rows are
    // claims over its calls; a dropped call may be the owner call or the
    // assertion helper, so they read as unconfirmed, not as established.
    for related in &mut finding.related_tests {
        let is_saturated = index.tests().iter().any(|test| {
            test.name == related.name
                && test.file == related.file
                && test.start_line == related.line
                && crate::analysis::extract::has_saturated_line(test.calls.iter())
        });
        if is_saturated
            && matches!(
                related.miss,
                Some(
                    RelatedTestMiss::NoCallPath
                        | RelatedTestMiss::NoAssertion
                        | RelatedTestMiss::MissingInput
                        | RelatedTestMiss::AssertionNotObserving
                )
            )
        {
            // Legacy decision-set preservation (#5563): before the explicit
            // role, rewriting an examined `assertion_not_observing` miss to
            // `observation_unconfirmed` is what made the row eligible for
            // the decision set, so the saturated examined-only row keeps
            // joining it. The role changes here by that existing rule, not
            // because of the miss value read.
            if related.is_examined_only() {
                related.role = crate::domain::RelatedTestRole::Contributing;
            }
            related.miss = Some(RelatedTestMiss::ObservationUnconfirmed);
        }
    }
    let subject = if saturated.is_empty() {
        "A related test".to_string()
    } else {
        saturated.join(", ")
    };
    if is_gap {
        let next_step = format!(
            "{subject} has a line with {} distinct calls, the per-line call budget, so ripr may not see every call there and does not report a gap. Split that line or check the test's assertions directly; add a test only if none checks the change.",
            crate::analysis::extract::MAX_CALL_FACTS_PER_LINE
        );
        withhold_gap(
            finding,
            BUDGET_LIMIT,
            BUDGET_FIRST_UNRESOLVED_EDGE,
            next_step,
            &saturated,
        );
        return true;
    }
    finding.static_limit_kind = Some(BUDGET_LIMIT);
    // Drop the absence claims over the test's calls, as `withhold_gap` does
    // for a gap: no oracle, no discriminator, no exact variant, no boundary
    // input (a dropped call such as `row(99)` could be the input), and the
    // missing-discriminator values and prescription built from them. The
    // finding's other missing evidence stays; the limit takes their place.
    let before_missing = finding.missing.len();
    finding.missing.retain(|line| {
        !BUDGET_ABSENCE_LINES.contains(&line.as_str())
            && !line.starts_with(MISSING_DISCRIMINATOR_VALUE_PREFIX)
    });
    let had_discriminators = !finding.activation.missing_discriminators.is_empty();
    finding.activation.missing_discriminators.clear();
    if finding.missing.len() != before_missing || had_discriminators {
        finding.missing.push(
            BUDGET_LIMIT
                .describe_for_family(&finding.probe.family)
                .into_owned(),
        );
        finding.recommended_next_step = Some(format!(
            "{subject} has a line with {} distinct calls, the per-line call budget, so ripr may not see every call or input there. Split that line or check the test directly; add a test only if none checks the change.",
            crate::analysis::extract::MAX_CALL_FACTS_PER_LINE
        ));
    }
    finding.evidence.extend([
        format!(
            "{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}{}",
            last_established_edge(finding, &saturated)
        ),
        format!("{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}{BUDGET_FIRST_UNRESOLVED_EDGE}"),
        format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/classify/gap-admission"),
        format!(
            "{LIMITATION_NON_CLAIM_PREFIX}no missing test, no weak oracle, and no test adequacy is established"
        ),
    ]);
    true
}

const PANIC_LIMIT: StaticLimitKind = StaticLimitKind::RustPanicOutcomeUnresolved;
const PANIC_FIRST_UNRESOLVED_EDGE: &str =
    "whether the changed code decides the panic the `#[should_panic]` test expects";
const PANIC_MACROS: [&str; 10] = [
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// The one predicate behind the `#[should_panic]` named limitation
/// (RIPR-SPEC-0240, #10703): the labels (`name` (file:line)) of the
/// directly-calling, assertion-free, non-ignored `#[should_panic]` tests among
/// `direct_related` whose expected panic the owner can raise at or after
/// `changed_line`. The finding pass (`check`) and the seam evidence pass
/// (`repair`) both call this, so neither calls a gap what the other withholds.
/// Empty means the predicate does not apply.
pub(in crate::analysis) fn should_panic_tests_deciding_changed_panic<'a>(
    owner: &crate::analysis::facts::FunctionFact,
    changed_line: usize,
    direct_related: impl IntoIterator<Item = (&'a str, &'a std::path::Path, usize)>,
    index: &RustIndex,
) -> Vec<String> {
    let body = owner.body.as_str();
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let tail_start: usize = body
        .split_inclusive('\n')
        .take(changed_line.saturating_sub(owner.start_line))
        .map(str::len)
        .sum();
    let invocations = panic_macro_arguments(&masked, tail_start);
    if invocations.is_empty() {
        return Vec::new();
    }
    // An `expected` message counts only when it is a literal argument of a
    // panicking macro invoked on or after the changed line: a message raised
    // before the change, or a literal the owner never panics with, does not
    // depend on it.
    let owner_literals: Vec<String> = invocations
        .into_iter()
        .filter_map(|arguments| body.get(arguments))
        .flat_map(string_literal_contents)
        .collect();
    direct_related
        .into_iter()
        .filter(|(name, file, line)| {
            index.tests().iter().any(|test| {
                test.name == *name
                    && test.file == *file
                    && test.start_line == *line
                    && test.assertions.is_empty()
                    && !is_ignored(test)
                    && expects_owner_panic(test, &owner_literals)
            })
        })
        .map(|(name, file, line)| {
            format!(
                "`{name}` ({}:{line})",
                file.display().to_string().replace('\\', "/")
            )
        })
        .collect()
}

/// #17462: the labels of the directly-calling, assertion-free, non-ignored
/// `#[should_panic(expected = "..")]` tests among `direct_related` whose
/// expected text was in a panicking macro's message on the changed line
/// (`before`, the old text) and is in no string literal of the owner now.
/// Such a test passed on the old message and cannot pass on the new one, so
/// "no assertion" is not established. An empty `expected` matches every
/// message and is left out.
fn should_panic_tests_expecting_removed_message<'a>(
    owner: &crate::analysis::facts::FunctionFact,
    before: &str,
    direct_related: impl IntoIterator<Item = (&'a str, &'a std::path::Path, usize)>,
    index: &RustIndex,
) -> Vec<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(before);
    let removed: Vec<String> = panic_macro_arguments(&masked, 0)
        .into_iter()
        .filter_map(|arguments| before.get(arguments))
        .flat_map(string_literal_contents)
        .collect();
    if removed.is_empty() {
        return Vec::new();
    }
    let current = string_literal_contents(&owner.body);
    direct_related
        .into_iter()
        .filter(|(name, file, line)| {
            index.tests().iter().any(|test| {
                test.name == *name
                    && test.file == *file
                    && test.start_line == *line
                    && test.assertions.is_empty()
                    && !is_ignored(test)
                    && expected_panic_text(test).is_some_and(|expected| {
                        !expected.is_empty()
                            && removed.iter().any(|old| old.contains(expected.as_str()))
                            && !current.iter().any(|now| now.contains(expected.as_str()))
                    })
            })
        })
        .map(|(name, file, line)| {
            format!(
                "`{name}` ({}:{line})",
                file.display().to_string().replace('\\', "/")
            )
        })
        .collect()
}

/// The text of a test's one `#[should_panic(expected = "..")]` attribute,
/// read as in [`expects_owner_panic`]; `None` for any other shape.
fn expected_panic_text(test: &TestFact) -> Option<String> {
    let mut found = test.attrs.iter().filter_map(|attr| {
        let compact: String = attr.chars().filter(|ch| !ch.is_whitespace()).collect();
        let arguments = compact
            .strip_prefix("#[should_panic(expected=")
            .and_then(|rest| rest.strip_suffix(")]"))?;
        if !(arguments.starts_with('"') && arguments.ends_with('"')) {
            return None;
        }
        match string_literal_contents(attr).as_slice() {
            [expected] => Some(expected.clone()),
            _ => None,
        }
    });
    let expected = found.next()?;
    found.next().is_none().then_some(expected)
}

/// RIPR-SPEC-0240: a `#[should_panic]` test with no assertion still has an
/// oracle, the panic outcome. When such a test calls the owner directly and
/// the owner can panic at or after the changed line, a changed guard may
/// decide that panic, so "no assertion" is not established and the
/// `reachable_unrevealed` gap is withheld under its own limit. A test with
/// `expected = ".."` counts only when that text is in a string literal of
/// the owner, since a different message means the panic comes from
/// elsewhere. ripr does not credit the panic either: a bare
/// `#[should_panic]` also passes on a panic from another callee. Returns
/// `true` when the finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_should_panic_gap(
    finding: &mut Finding,
    index: &RustIndex,
) -> bool {
    if finding.static_limit_kind.is_some() || finding.class != ExposureClass::ReachableUnrevealed {
        return false;
    }
    let Some(owner_id) = finding.probe.owner.as_ref() else {
        return false;
    };
    let changed_line = finding.probe.location.line;
    let Some(owner) = index.functions().iter().find(|function| {
        function.id == *owner_id
            && function.start_line <= changed_line
            && changed_line <= function.end_line
    }) else {
        return false;
    };
    let direct_related = finding
        .related_tests
        .iter()
        .filter(|related| related.relation_reason == Some(RelationReason::DirectOwnerCall))
        .map(|related| (related.name.as_str(), related.file.as_path(), related.line));
    let direct_related: Vec<_> = direct_related.collect();
    let panicking = should_panic_tests_deciding_changed_panic(
        owner,
        changed_line,
        direct_related.iter().copied(),
        index,
    );
    if panicking.is_empty() {
        // #17462: the edit rewrote the message of a panic on the changed
        // line, and a test expects text only the old message held.
        let expecting = finding
            .probe
            .before
            .as_deref()
            .map_or_else(Vec::new, |before| {
                should_panic_tests_expecting_removed_message(owner, before, direct_related, index)
            });
        if expecting.is_empty() {
            return false;
        }
        let next_step = format!(
            "{} expects a panic message that this change removes, so it fails if its input still reaches this panic. ripr does not resolve which panic a test hits, so it does not report a gap. Run that test to confirm the new message is intended, then update its `expected` text.",
            expecting.join(", ")
        );
        withhold_gap(
            finding,
            PANIC_LIMIT,
            PANIC_FIRST_UNRESOLVED_EDGE,
            next_step,
            &expecting,
        );
        return true;
    }
    let next_step = format!(
        "{} calls this code and passes only if something panics, and ripr does not resolve whether the panic comes from the changed code or from an earlier call, so it does not report a gap. Check that the test's input reaches the changed check and that no earlier call can panic first; add a test only if either fails.",
        panicking.join(", ")
    );
    withhold_gap(
        finding,
        PANIC_LIMIT,
        PANIC_FIRST_UNRESOLVED_EDGE,
        next_step,
        &panicking,
    );
    true
}

const DEBUG_ASSERTION_LIMIT: StaticLimitKind = StaticLimitKind::RustDebugAssertionProfileUnresolved;
const DEBUG_ASSERTION_FIRST_UNRESOLVED_EDGE: &str =
    "whether the tests run with debug assertions, which the `debug_assert_eq!` check needs";
/// Evidence marker carrying one `debug_assert_eq!` pin from the classifier
/// (`ClassifiedProbeEvidence::debug_assert_eq_pins`) to this post-pass.
pub(in crate::analysis) const DEBUG_ASSERT_EQ_PIN_PREFIX: &str =
    "gap_admission: debug_assert_eq! pin by ";

/// #8051: a related direct-call test whose bare `debug_assert_eq!` the
/// owner-return pin admits under every gate it applies to `assert_eq!`
/// (`OwnerReturnPin::admits_debug_assert_eq`) discriminates under the
/// default `cargo test` profile, where debug assertions run, and never under
/// `--release`, where they are compiled out. ripr does not resolve which
/// profile runs the tests, so neither the gap nor credit is established: the
/// gap is withheld under its own limit. The decision is the owner pin's;
/// this post-pass only consumes its marker, after every producer-named
/// limit. Returns `true` when the finding was rewritten to `static_unknown`.
pub(in crate::analysis) fn withhold_debug_assertion_gap(finding: &mut Finding) -> bool {
    let mut checking = Vec::new();
    finding
        .evidence
        .retain(|line| match line.strip_prefix(DEBUG_ASSERT_EQ_PIN_PREFIX) {
            Some(label) => {
                checking.push(label.to_string());
                false
            }
            None => true,
        });
    if checking.is_empty()
        || finding.static_limit_kind.is_some()
        || !matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        )
    {
        return false;
    }
    // The `assert_eq!` twin of this check is credited only when the changed
    // behavior is also reached, activated and propagated; an off-boundary
    // input leaves its own missing discriminator, which the twin keeps as a
    // gap. Withholding here would hide that gap behind the profile limit.
    let ripr = &finding.ripr;
    if [&ripr.reach, &ripr.infect, &ripr.propagate]
        .iter()
        .any(|stage| stage.state != StageState::Yes)
    {
        return false;
    }
    let next_step = format!(
        "{} pins this code's result with `debug_assert_eq!`, which runs under the default test profile and is compiled out with `--release`, so ripr does not report a gap. If the tests may run with `--release`, use `assert_eq!` instead.",
        checking.join(", ")
    );
    withhold_gap(
        finding,
        DEBUG_ASSERTION_LIMIT,
        DEBUG_ASSERTION_FIRST_UNRESOLVED_EDGE,
        next_step,
        &checking,
    );
    true
}

/// The byte ranges of the bracketed arguments of every panicking macro
/// invoked at or after byte `from` of the masked body: `name!(..)`,
/// `name![..]` or `name!{..}` (`std::panic!` and `core::panic!` included;
/// `debug_assert!` is not `assert!`, and `todo != 0` is a comparison). An
/// invocation whose brackets do not close in the body is left out.
fn panic_macro_arguments(masked: &str, from: usize) -> Vec<std::ops::Range<usize>> {
    let boundary = |ch: char| !(ch.is_alphanumeric() || ch == '_');
    let mut arguments = Vec::new();
    for name in PANIC_MACROS {
        for (at, _) in masked.match_indices(name).filter(|(at, _)| *at >= from) {
            if !masked[..at].chars().next_back().is_none_or(boundary) {
                continue;
            }
            let after_name = &masked[at + name.len()..];
            let Some(after_bang) = after_name.trim_start().strip_prefix('!') else {
                continue;
            };
            let open = masked.len() - after_bang.trim_start().len();
            if !masked[open..].starts_with(['(', '[', '{']) {
                continue;
            }
            let mut depth = 0usize;
            for (offset, ch) in masked[open..].char_indices() {
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => {
                        depth -= 1;
                        if depth == 0 {
                            arguments.push(open..open + offset + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    arguments
}

/// Whether `test` carries `#[ignore]`, so a default run never executes it.
pub(in crate::analysis) fn is_ignored(test: &TestFact) -> bool {
    test.attrs.iter().any(|attr| {
        let compact: String = attr.chars().filter(|ch| !ch.is_whitespace()).collect();
        compact == "#[ignore]"
            || compact.starts_with("#[ignore=")
            || cfg_predicates::attribute_introduces_bare(attr, "ignore")
    })
}

/// Whether `test` is a `#[should_panic]` test whose expected panic the
/// owner can raise: a bare attribute, `expected = ""` (which matches any
/// message), or `expected = ".."` whose text is in one of the owner's panic
/// message literals. An attribute ripr cannot read keeps the gap.
fn expects_owner_panic(test: &TestFact, owner_literals: &[String]) -> bool {
    test.attrs.iter().any(|attr| {
        let compact: String = attr.chars().filter(|ch| !ch.is_whitespace()).collect();
        if compact == "#[should_panic]" {
            return true;
        }
        let Some(arguments) = compact
            .strip_prefix("#[should_panic(expected=")
            .and_then(|rest| rest.strip_suffix(")]"))
        else {
            return false;
        };
        // Read the literal from the original text so inner spaces survive.
        if !(arguments.starts_with('"') && arguments.ends_with('"')) {
            return false;
        }
        match string_literal_contents(attr).as_slice() {
            [expected] => {
                owner_literals
                    .iter()
                    .any(|literal| literal.contains(expected.as_str()))
                    || expected.is_empty()
            }
            _ => false,
        }
    })
}

fn gap_rests_on_refusal(finding: &Finding) -> bool {
    // A producer that already named a limit owns the finding's explanation.
    finding.static_limit_kind.is_none()
        && finding.class == ExposureClass::ReachableUnrevealed
        && finding.ripr.reveal.observe.state == StageState::No
        && finding.ripr.reveal.observe.summary == ASSERTION_CONTEXT_UNESTABLISHED
}

/// Refusal scope is computed per finding, so every related test is a
/// candidate source of the refused assertions. The rows are already ranked
/// strongest relation first.
fn judged_tests(finding: &Finding) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for test in &finding.related_tests {
        let label = format!(
            "`{}` ({}:{})",
            test.name,
            test.file.display().to_string().replace('\\', "/"),
            test.line
        );
        if !names.contains(&label) {
            names.push(label);
        }
        if names.len() == JUDGED_TEST_LIMIT {
            break;
        }
    }
    names
}

fn last_established_edge(finding: &Finding, judged: &[String]) -> String {
    if judged.is_empty() {
        format!(
            "reach {}: {}",
            finding.ripr.reach.state.as_str(),
            finding.ripr.reach.summary
        )
    } else {
        format!("related tests {}", judged.join(", "))
    }
}

fn next_step(judged: &[String], macro_name: &str, finding: &Finding) -> String {
    let tests = if judged.is_empty() {
        "the tests that call this code".to_string()
    } else {
        judged.join(", ")
    };
    if let Some(reason) = crate::domain::assertion_not_credited_reason(&finding.evidence)
        && let Some(kind) = crate::domain::guard_refusal_kind(reason)
    {
        return match kind {
            crate::domain::GuardRefusalKind::ValueGuard => format!(
                "ripr could not tell whether a conditional return skips the assertion in {tests}, because that depends on a value it does not evaluate, so it does not report a gap. Check that one of them compares the changed value; add a test only if none does."
            ),
            crate::domain::GuardRefusalKind::GuardedReturn => format!(
                "ripr could not tell whether a conditional return skips the assertion in {tests} on the executed path, so it does not report a gap. Check that one of them compares the changed value; add a test only if none does."
            ),
        };
    }
    format!(
        "ripr could not read whether the assertions in {tests} run as the standard `{macro_name}!`, so it does not report a gap. Check that one of them compares the changed value; add a test only if none does."
    )
}

#[cfg(test)]
mod tests;
