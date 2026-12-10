//! One Effect execution must carry the changed payload into its own oracle.
//! The result feeds the ordinary TypeScript classifier before actionability,
//! row misses and public projections are derived.

use super::effect_profile::{EffectVersion, resolve};
use super::effect_program::{EffectProgramDisposition as Disposition, EffectProgramEvidence};
use super::*;

pub(crate) struct EffectEvidence {
    pub(crate) class: ExposureClass,
    pub(crate) execution: &'static str,
    pub(crate) reach: StageState,
    pub(crate) infect: StageState,
    pub(crate) propagate: StageState,
    pub(crate) observe: StageState,
    pub(crate) discriminate: StageState,
    pub(crate) summary: String,
    pub(crate) recommendation: String,
    pub(crate) evidence: Vec<String>,
    selected_candidate: usize,
    selected_assertion: Option<usize>,
}

impl EffectEvidence {
    pub(crate) fn oracle_metadata(
        &self,
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) -> Vec<String> {
        let Some(candidate) = candidates.get(self.selected_candidate) else {
            return Vec::new();
        };
        let Some(assertion) = (self.execution == "observed")
            .then_some(self.selected_assertion)
            .flatten()
            .and_then(|index| candidate.test.assertions.get(index))
        else {
            return Vec::new();
        };
        oracle_metadata_evidence_lines(
            assertion,
            &candidate.test.file,
            candidate.test.evidence_line(assertion),
        )
    }

    /// Keep the public witness on the same assertion that established exposure.
    pub(crate) fn project_rows(
        &self,
        rows: &mut [RelatedTest],
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) {
        if self.execution != "observed" {
            return;
        }
        let Some((row, candidate)) = rows
            .get_mut(self.selected_candidate)
            .zip(candidates.get(self.selected_candidate))
        else {
            return;
        };
        let Some(assertion) = self
            .selected_assertion
            .and_then(|index| candidate.test.assertions.get(index))
        else {
            return;
        };
        row.oracle_kind = assertion.oracle_kind.clone();
        row.oracle_strength = assertion.oracle_strength.clone();
        row.oracle = Some(assertion_oracle_text(assertion));
        row.miss = None;
        row.miss_support = None;
    }

    pub(crate) fn headline(&self, rows: &[RelatedTest]) -> Option<String> {
        (self.execution == "observed")
            .then(|| {
                rows.get(self.selected_candidate)
                    .map(RelatedTest::headline_observer_evidence)
            })
            .flatten()
    }
}

/// Select evidence within a test first. One positive witness can establish
/// exposure; unresolved alternatives prevent a confident negative conclusion.
pub(crate) struct EffectLineChange<'a> {
    pub(crate) line: usize,
    pub(crate) after: &'a str,
    pub(crate) before: Option<&'a str>,
    pub(crate) single_line_replacement: bool,
    pub(crate) whole_owner_added: bool,
}

pub(crate) fn assess(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    change: EffectLineChange<'_>,
    alias_map: Option<&TsAliasMap>,
    root: Option<&Path>,
) -> Option<EffectEvidence> {
    let EffectLineChange {
        line,
        after: line_text,
        before: old_line,
        single_line_replacement,
        whole_owner_added,
    } = change;
    let mut analyzed: Vec<_> = candidates
        .iter()
        .map(|candidate| {
            (candidate.owner_path() == TypeScriptOwnerPathDisposition::TrustedOwnerPath
                && candidate.relation.uses_oracle())
            .then(|| effect_program::analyze(owner, candidate, line, alias_map, root))
            .flatten()
        })
        .collect();
    if analyzed.iter().all(Option::is_none) {
        return None;
    }
    let mut best: Option<(u8, EffectEvidence)> = None;
    for (candidate_index, candidate) in candidates.iter().enumerate() {
        if candidate.owner_path() != TypeScriptOwnerPathDisposition::TrustedOwnerPath
            || !candidate.relation.uses_oracle()
        {
            continue;
        }
        // An ordinary exact test remains a witness when a second Effect test
        // discards the same eager owner's value. Do not apply this interpreter
        // to ordinary-only owners: an actual Effect path admitted it above.
        let Some(mut result) = analyzed[candidate_index]
            .take()
            .or_else(|| effect_program::analyze_eager(owner, candidate, line, alias_map, root))
        else {
            continue;
        };
        let profile = result
            .requires_effect_profile
            .then(|| root.map(|root| resolve(&owner.file, root)))
            .flatten();
        let test_profile = result
            .requires_effect_profile
            .then(|| root.map(|root| resolve(&candidate.test.file, root)))
            .flatten();
        let version = profile
            .as_ref()
            .map_or(EffectVersion::Unresolved, |profile| profile.version);
        if result.requires_effect_profile
            && (version == EffectVersion::Unresolved
                || test_profile
                    .as_ref()
                    .is_none_or(|test| test.version != version))
        {
            result.disposition = Disposition::Unresolved;
            result.reason = "effect_version_unresolved";
        }
        if result.requires_effect_profile
            && candidate.test.effect_execution != TypeScriptEffectTestExecution::Ordinary
            && test_profile
                .as_ref()
                .is_none_or(|profile| !profile.adapter_compatible)
        {
            result.disposition = Disposition::Unresolved;
            result.reason = "effect_test_adapter_version_unresolved";
        }
        if candidate.test.conditional_registration.is_some() {
            result.disposition = Disposition::Unresolved;
            result.reason = "effect_conditional_registration";
        }
        let resolution_gap = (result.requires_effect_profile
            && result.disposition != Disposition::Unresolved)
            .then(|| {
                let root = root?;
                super::effect_resolution::limitation(&owner.file, &owner.imports, alias_map, root)
                    .or_else(|| {
                        super::effect_resolution::limitation(
                            &candidate.test.file,
                            &candidate.test.imports_in_file,
                            alias_map,
                            root,
                        )
                    })
            })
            .flatten();
        if let Some(gap) = &resolution_gap {
            result.disposition = Disposition::Unresolved;
            result.reason = gap.reason;
        }
        let mut infection = StageState::Unknown;
        if matches!(
            result.disposition,
            Disposition::Observed | Disposition::ExecutedUnobserved
        ) {
            // The line-pair belongs to the entire old owner only when the
            // diff proves a single replacement. Patching one of several edits
            // into the new owner would invent a program that never existed.
            let before = old_line
                .filter(|_| single_line_replacement)
                .and_then(|old| {
                    let before_owner = owner_before(owner, line, line_text, old)?;
                    effect_program::analyze_eager(&before_owner, candidate, line, alias_map, root)
                });
            let requires_before = old_line.is_some() || !whole_owner_added;
            if requires_before && before.is_none() {
                result.disposition = Disposition::Unresolved;
                result.reason = "effect_before_program_unresolved";
            } else if before
                .as_ref()
                .is_some_and(|before| before.channel != result.channel)
            {
                // A tag assertion may discriminate a success/failure change.
                // Payload-only interpretation cannot call that a test gap.
                result.disposition = Disposition::Unresolved;
                result.reason = "effect_channel_change_unresolved";
            } else {
                infection = completed_payload_infection(&result, before.as_ref());
                if result.disposition == Disposition::Observed {
                    match discriminates(
                        candidate.test,
                        &mut result,
                        before.as_ref(),
                        requires_before,
                    ) {
                        Some(true) => {}
                        Some(false) => {
                            result.disposition = Disposition::ExecutedUnobserved;
                            result.reason = if before.as_ref().is_some_and(|before| {
                                before.test_completion
                                    == effect_program::EffectProgramTestCompletion::AssertionFailed
                                    && result.test_completion == before.test_completion
                            }) {
                                "effect_test_outcome_unchanged"
                            } else if infection == StageState::No {
                                "effect_invocation_output_unchanged"
                            } else {
                                "effect_oracle_does_not_discriminate"
                            };
                        }
                        None => {
                            result.disposition = Disposition::Unresolved;
                            result.reason = "effect_discriminator_unresolved";
                            infection = StageState::Unknown;
                        }
                    }
                }
            }
        }
        let rank = match result.disposition {
            Disposition::Observed => 4,
            Disposition::Unresolved => 3,
            Disposition::ExecutedUnobserved => 2,
            Disposition::NotExecuted => 1,
        };
        if best.as_ref().is_some_and(|(previous, _)| *previous >= rank) {
            continue;
        }
        let mut evidence = project(owner, candidate.test, &result, version, infection);
        evidence.selected_candidate = candidate_index;
        if let Some(config) = resolution_gap.and_then(|gap| gap.config) {
            evidence.evidence.push(format!(
                "typescript_effect_resolution_config: {}",
                normalized_path(&config)
            ));
        }
        if let Some(profile) = profile {
            evidence.evidence.push(format!(
                "typescript_effect_profile_basis: {}{}",
                profile.reason,
                profile.manifest.as_ref().map_or(String::new(), |path| {
                    format!(" ({})", normalized_path(path))
                })
            ));
        }
        best = Some((rank, evidence));
    }
    best.map(|(_, evidence)| evidence)
}

fn project(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    result: &EffectProgramEvidence,
    version: EffectVersion,
    infect: StageState,
) -> EffectEvidence {
    let (class, execution, reach, propagate, observe, discriminate, summary, recommendation) =
        match result.disposition {
            Disposition::Observed => (
                ExposureClass::Exposed,
                "observed",
                StageState::Yes,
                StageState::Yes,
                StageState::Yes,
                StageState::Yes,
                format!(
                    "Test `{}` executes `{}` and checks its {} payload with an exact assertion from the same execution.",
                    test.name, owner.name, channel(result)
                ),
                "Keep the exact payload assertion attached to this completed execution.".to_string(),
            ),
            Disposition::NotExecuted => (
                ExposureClass::WeaklyExposed,
                "not_executed",
                StageState::Weak,
                StageState::No,
                StageState::No,
                StageState::No,
                format!(
                    "Related test `{}` constructs or references `{}`, but does not execute the Effect program whose payload changed.",
                    test.name, owner.name
                ),
                "Execute the program with an awaited runner or yield it inside an Effect test, then assert the completed payload.".to_string(),
            ),
            Disposition::ExecutedUnobserved if result.reason == "effect_test_outcome_unchanged" => (
                ExposureClass::WeaklyExposed,
                "executed_unobserved",
                StageState::Yes,
                StageState::Yes,
                StageState::Yes,
                StageState::No,
                format!(
                    "The modeled test `{}` fails an exact assertion with both versions of `{}`; a different failing assertion does not establish a different test outcome.",
                    test.name, owner.name
                ),
                "Establish a passing test baseline, then check whether this input and assertion distinguish the changed behavior.".to_string(),
            ),
            Disposition::ExecutedUnobserved if result.reason == "effect_invocation_output_unchanged" => (
                ExposureClass::WeaklyExposed,
                "executed_unobserved",
                StageState::Yes,
                StageState::Yes,
                StageState::Yes,
                StageState::No,
                format!(
                    "Test `{}` executes `{}` and asserts its payload, but the old and new programs produce the same completed value for every modeled invocation in this test.",
                    test.name, owner.name
                ),
                "Exercise an input that changes the completed value, or review whether this edit changes behavior; the existing exact assertion is not missing.".to_string(),
            ),
            Disposition::ExecutedUnobserved => (
                ExposureClass::WeaklyExposed,
                "executed_unobserved",
                StageState::Yes,
                StageState::Weak,
                StageState::Weak,
                StageState::No,
                format!(
                    "Test `{}` executes `{}`, but its assertions do not distinguish this changed {} payload; a discarded result, replacement value or wrapper tag does not check the payload.",
                    test.name, owner.name, channel(result)
                ),
                "Assert the changed success or error payload from this execution before a combinator discards or replaces it.".to_string(),
            ),
            Disposition::Unresolved => (
                ExposureClass::StaticUnknown,
                "unresolved",
                StageState::Unknown,
                StageState::Unknown,
                StageState::Unknown,
                StageState::Unknown,
                format!(
                    "The Effect path from `{}` through test `{}` is unresolved ({}) at {}:{}; this is a limit of the static model, not an established test gap.",
                    owner.name, test.name, result.reason, normalized_path(&test.file), test.line
                ),
                "Review this Effect path with its existing test and pinned package version; no test repair is inferred from unresolved execution evidence.".to_string(),
            ),
        };
    let mut evidence = vec![
        format!("typescript_effect_execution: {execution}"),
        format!("typescript_effect: {}", result.reason),
        format!(
            "typescript_effect_profile: {}",
            if result.requires_effect_profile {
                version.as_str()
            } else {
                "not_required"
            }
        ),
        format!("typescript_effect_channel: {}", channel(result)),
        format!(
            "typescript_effect_test: {}:{} ({})",
            normalized_path(&test.file),
            test.line,
            test.name
        ),
    ];
    if let Some(line) = result.assertion_line {
        evidence.push(format!(
            "typescript_effect_assertion: {}:{line}",
            normalized_path(&test.file)
        ));
    }
    if result.disposition == Disposition::Unresolved {
        // Use the shared limitation projection so every public card keeps the
        // analyzer limitation distinct from a request for another assertion.
        evidence.push(format!(
            "static_limit typescript_effect_execution_unresolved: {}",
            result.reason
        ));
        evidence.extend(
            TypeScriptNamedLimitation {
                name: "typescript_effect_execution_unresolved",
                sample_source: format!("{}:{}", normalized_path(&test.file), test.line),
                why_not_actionable: summary.clone(),
                repair_route: "analysis/typescript-effect-programs",
            }
            .evidence_lines(),
        );
    }
    EffectEvidence {
        class,
        execution,
        reach,
        infect,
        propagate,
        observe,
        discriminate,
        summary,
        recommendation,
        evidence,
        selected_candidate: 0,
        selected_assertion: result.assertion_index,
    }
}

fn channel(result: &EffectProgramEvidence) -> &'static str {
    use super::effect_program::EffectProgramChannel;
    match result.channel {
        EffectProgramChannel::Success => "success",
        EffectProgramChannel::Error => "error",
        EffectProgramChannel::Defect => "defect",
        EffectProgramChannel::Unknown => "unknown",
    }
}

/// Reconstruct the old owner without confusing an initializer's span with
/// the containing `export const` declaration or a function's `export` prefix.
fn owner_before(
    owner: &TypeScriptOwner,
    line: usize,
    new_line: &str,
    old_line: &str,
) -> Option<TypeScriptOwner> {
    let source = owner.source_text.as_deref()?;
    let index = line.checked_sub(owner.source_start_line())?;
    let mut lines: Vec<_> = source.split('\n').map(str::to_owned).collect();
    let current = lines.get(index)?;
    if current.is_empty() {
        return None;
    }
    let mut matches = new_line.match_indices(current.as_str());
    let (start, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let suffix = new_line.len().checked_sub(start + current.len())?;
    let end = old_line.len().checked_sub(suffix)?;
    if new_line.get(..start)? != old_line.get(..start)?
        || new_line.get(start + current.len()..)? != old_line.get(end..)?
    {
        return None;
    }
    let replacement = old_line.get(start..end)?;
    *lines.get_mut(index)? = replacement.to_string();
    let mut before = owner.clone();
    before.source_text = Some(lines.join("\n"));
    Some(before)
}

fn discriminates(
    test: &TypeScriptTest,
    after: &mut EffectProgramEvidence,
    before: Option<&EffectProgramEvidence>,
    requires_before: bool,
) -> Option<bool> {
    // A current-value witness has no passing baseline to establish the test's
    // outcome. It is useful only when the whole modeled test completes.
    if before.is_none()
        && after.test_completion != effect_program::EffectProgramTestCompletion::Completed
    {
        return None;
    }
    if before.is_some_and(|before| {
        before.disposition != Disposition::Observed || before.channel != after.channel
    }) {
        return None;
    }
    if after.test_completion == effect_program::EffectProgramTestCompletion::Unresolved
        || before.is_some_and(|before| {
            before.test_completion == effect_program::EffectProgramTestCompletion::Unresolved
        })
    {
        return None;
    }
    if before.is_some_and(|before| {
        before.test_completion == effect_program::EffectProgramTestCompletion::AssertionFailed
            && before.test_completion == after.test_completion
    }) {
        return Some(false);
    }
    let mut unresolved = false;
    for observation in &after.observations {
        let before_observation = before.and_then(|before| {
            before.observations.iter().find(|before| {
                before.assertion_index == observation.assertion_index
                    && before.execution == observation.execution
            })
        });
        let result =
            discriminates_observation(test, observation, before_observation, requires_before);
        match result {
            Some(true) => {
                after.assertion_index = Some(observation.assertion_index);
                after.assertion_line = Some(observation.assertion_line);
                after.changed_value = observation.changed_value.clone();
                return Some(true);
            }
            None => unresolved = true,
            Some(false) => {}
        }
    }
    if after.observations.is_empty() || unresolved {
        None
    } else {
        Some(false)
    }
}

fn discriminates_observation(
    test: &TypeScriptTest,
    after: &effect_program::EffectProgramObservation,
    before: Option<&effect_program::EffectProgramObservation>,
    requires_before: bool,
) -> Option<bool> {
    let assertion = test.assertions.get(after.assertion_index)?;
    if assertion.line != after.assertion_line {
        return None;
    }
    let expected = assertion.expected_value_or_variant.as_deref()?;
    let after_accepts = effect_program::exact_assertion_accepts(
        after.changed_value.as_deref()?,
        expected,
        &assertion.matcher,
    )?;
    let Some(before) = before else {
        return (!requires_before).then_some(after_accepts);
    };
    if before.assertion_index != after.assertion_index
        || before.assertion_line != after.assertion_line
        || before.execution != after.execution
    {
        return None;
    }
    if effect_program::same_completed_payload(
        before.completed_value.as_deref()?,
        after.completed_value.as_deref()?,
    )? {
        return Some(false);
    }
    let before_accepts = effect_program::exact_assertion_accepts(
        before.changed_value.as_deref()?,
        expected,
        &assertion.matcher,
    )?;
    Some(before_accepts != after_accepts)
}

/// Infection belongs to every executed owner invocation, including a result
/// that was discarded before any assertion. An observed unchanged call cannot
/// erase infection in a different call whose payload was never checked.
fn completed_payload_infection(
    after: &EffectProgramEvidence,
    before: Option<&EffectProgramEvidence>,
) -> StageState {
    let Some(before) = before.filter(|before| {
        matches!(
            before.disposition,
            Disposition::Observed | Disposition::ExecutedUnobserved
        ) && before.channel == after.channel
    }) else {
        return StageState::Unknown;
    };
    let mut unresolved =
        after.executions.is_empty() || after.executions.len() != before.executions.len();
    for after in &after.executions {
        let previous = before
            .executions
            .iter()
            .find(|before| before.execution == after.execution);
        let same = previous.and_then(|before| {
            effect_program::same_completed_payload(
                before.completed_value.as_deref()?,
                after.completed_value.as_deref()?,
            )
        });
        match same {
            Some(false) => return StageState::Yes,
            Some(true) => {}
            None => unresolved = true,
        }
    }
    if unresolved {
        StageState::Unknown
    } else {
        StageState::No
    }
}

/// Retain initializer source only for an actual import-rooted Effect value.
/// Ordinary module initializers keep their existing representation.
pub(crate) fn initializer_source(
    expression: &Expression<'_>,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
) -> Option<String> {
    #[derive(Clone, Copy)]
    enum Root {
        Library,
        Module,
    }
    fn supported_module(name: &str) -> bool {
        matches!(
            name,
            "Effect" | "Layer" | "Context" | "Stream" | "Schema" | "Fiber" | "Ref"
        )
    }
    fn rooted(
        expression: &Expression<'_>,
        imports: &[TypeScriptImport],
        depth: usize,
    ) -> Option<Root> {
        if depth > 16 {
            return None;
        }
        match expression.get_inner_expression() {
            Expression::Identifier(id) => imports.iter().find_map(|import| {
                if import.local != id.name.as_str() {
                    return None;
                }
                if import.source == "effect" {
                    if import.namespace {
                        return Some(Root::Library);
                    }
                    return import
                        .imported
                        .as_deref()
                        .filter(|name| supported_module(name))
                        .map(|_| Root::Module);
                }
                import
                    .source
                    .strip_prefix("effect/")
                    .filter(|module| supported_module(module))
                    .filter(|_| {
                        import.namespace
                            || import
                                .imported
                                .as_deref()
                                .is_some_and(|name| name != "default")
                    })
                    .map(|_| Root::Module)
            }),
            Expression::StaticMemberExpression(member) => {
                match rooted(&member.object, imports, depth + 1)? {
                    Root::Library => {
                        supported_module(member.property.name.as_str()).then_some(Root::Module)
                    }
                    Root::Module => Some(Root::Module),
                }
            }
            Expression::CallExpression(call) => match rooted(&call.callee, imports, depth + 1)? {
                Root::Library => None,
                Root::Module => Some(Root::Module),
            },
            _ => None,
        }
    }
    matches!(rooted(expression, imports, 0), Some(Root::Module))
        .then(|| {
            let span = expression.span();
            source
                .get(span.start as usize..span.end as usize)
                .map(str::to_owned)
        })
        .flatten()
}
