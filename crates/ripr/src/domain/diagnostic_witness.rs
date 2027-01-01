use super::{ExposureClass, Finding, LanguageId, MissingDiscriminatorFact, RelatedTest};

// The limitation sentences are JSON values; the human repair brief rewords them
// by matching these constants (#20589).
pub(crate) const WITNESS_LIMIT_NO_DISCRIMINATOR: &str =
    "The producer did not resolve an exact missing discriminator.";
pub(crate) const WITNESS_LIMIT_NO_FIX_SITE: &str =
    "The producer did not identify a related test target.";
pub(crate) const WITNESS_LIMIT_NO_ORACLE_TEXT: &str =
    "The producer identified a test target but did not provide its oracle text.";
pub(crate) const WITNESS_LIMIT_NO_ORACLE_LINE: &str =
    "The producer did not provide an exact assertion source location.";
pub(crate) const WITNESS_LIMIT_NO_ASSERTION: &str =
    "No producer-owned symbol-resolved assertion template is available.";

/// The bounded, producer-backed witness projected by passive editor diagnostics.
///
/// This type deliberately contains no renderer-derived assertion or target.  A
/// missing field is retained as a named limitation so a client can distinguish
/// unavailable producer evidence from an empty or guessed value.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosticWitness {
    pub kind: String,
    pub probe_family: String,
    pub changed_expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// #15420: the old line's `if`/`while` condition, when `before` is a
    /// whole old line and `after` is only the new condition. Display only:
    /// it puts the old side at the granularity of `after`. Absent when
    /// `before` is already at that granularity or the old condition is not
    /// established from the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sink: Option<String>,
    pub missing_discriminators: Vec<MissingDiscriminatorFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_site: Option<DiagnosticFixSite>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_assertion: Option<String>,
    pub explain_command: String,
    pub confidence: DiagnosticConfidence,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<DiagnosticWitnessLimitation>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosticFixSite {
    pub file: String,
    pub line: usize,
    pub test_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_oracle: Option<String>,
    pub oracle_kind: String,
    pub oracle_strength: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oracle_location: Option<DiagnosticSourceLocation>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosticSourceLocation {
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosticConfidence {
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_contract_confidence"
    )]
    pub value: Option<f32>,
    pub basis: String,
}

/// A confidence at the two-decimal precision of the output contract
/// (`docs/OUTPUT_SCHEMA.md`), as the `f64` a JSON value carries.
///
/// `check` JSON and human output print `{:.2}`; widening the stored `f32`
/// straight to `f64` would serialize `0.4` as `0.4000000059604645`. The LSP
/// diagnostic payload, the context packet witness and SARIF
/// `properties.confidence` all go through this one helper (#10717).
pub(crate) fn contract_confidence(value: f32) -> f64 {
    format!("{value:.2}")
        .parse()
        .unwrap_or_else(|_| f64::from(value))
}

fn serialize_contract_confidence<S: serde::Serializer>(
    value: &Option<f32>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_f64(contract_confidence(*value)),
        None => serializer.serialize_none(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosticWitnessLimitation {
    pub kind: String,
    pub detail: String,
}

impl DiagnosticWitness {
    /// Build a witness only for findings that represent an unresolved or
    /// weakly observed behavior.  A fully exposed finding is not relabeled as
    /// a gap merely because it has a probe.
    pub fn from_finding(finding: &Finding) -> Option<Self> {
        if matches!(finding.class, ExposureClass::Exposed)
            && finding.activation.missing_discriminators.is_empty()
        {
            return None;
        }

        let best_test = Self::selected_related_test(finding);
        // `observed_values` is finding-wide and does not identify the
        // selected related test.  Do not guess an assertion location by
        // matching text; the test's own line remains the only producer-owned
        // fix-site location available until the analyzer supplies oracle
        // identity.
        let oracle_location = None;
        let fix_site = best_test.map(|test| DiagnosticFixSite {
            file: display_path(&test.file),
            line: test.line,
            test_name: test.name.clone(),
            current_oracle: test
                .oracle
                .clone()
                .filter(|oracle| !oracle.trim().is_empty()),
            oracle_kind: test.oracle_kind.as_str().to_string(),
            oracle_strength: test.oracle_strength.as_str().to_string(),
            oracle_location: oracle_location.clone(),
        });

        let mut limitations = Vec::new();
        if finding.activation.missing_discriminators.is_empty() {
            limitations.push(limitation(
                "missing_discriminator_unavailable",
                WITNESS_LIMIT_NO_DISCRIMINATOR,
            ));
        }
        match best_test {
            None => limitations.push(limitation(
                "fix_site_unavailable",
                WITNESS_LIMIT_NO_FIX_SITE,
            )),
            Some(test) if test.oracle.as_deref().is_none_or(str::is_empty) => {
                limitations.push(limitation(
                    "oracle_text_unavailable",
                    WITNESS_LIMIT_NO_ORACLE_TEXT,
                ));
            }
            Some(_) if oracle_location.is_none() => limitations.push(limitation(
                "oracle_source_location_unavailable",
                WITNESS_LIMIT_NO_ORACLE_LINE,
            )),
            Some(_) => {}
        }
        // No Finding field currently carries a canonical, symbol-resolved
        // assertion template.  Keep the limitation explicit until a producer
        // supplies one; do not synthesize it from the missing value or prose.
        limitations.push(limitation(
            "suggested_assertion_unavailable",
            WITNESS_LIMIT_NO_ASSERTION,
        ));

        Some(Self {
            kind: "static_discriminator_gap".to_string(),
            probe_family: finding.probe.family.as_str().to_string(),
            changed_expression: finding.probe.expression.clone(),
            before: finding.probe.before.clone(),
            before_condition: crate::analysis::old_condition_of_whole_line(finding),
            after: finding.probe.after.clone(),
            expected_sink: finding
                .flow_sinks
                .first()
                .map(|sink| sink.kind.as_str().to_string())
                .or_else(|| finding.probe.expected_sinks.first().cloned()),
            missing_discriminators: finding.activation.missing_discriminators.clone(),
            fix_site,
            suggested_assertion: None,
            explain_command: format!(
                "ripr explain --root . {}",
                crate::agent::loop_commands::shell_arg(&finding.id)
            ),
            confidence: DiagnosticConfidence {
                value: finding.confidence.is_finite().then_some(finding.confidence),
                basis: "static_only".to_string(),
            },
            limitations,
        })
    }

    /// Whether the fix-site picker could choose this row: any relation
    /// except proximity alone (#5354). Shared so other owners that name a
    /// test apply the same floor.
    pub(crate) fn may_be_fix_site(test: &RelatedTest) -> bool {
        is_call_bearing(test)
    }

    /// Keep typed oracle metadata bound to the same test as the public witness.
    /// Renderers must not reconstruct this selection from its string DTO fields.
    pub(crate) fn selected_related_test(finding: &Finding) -> Option<&RelatedTest> {
        // The analyzer's suggested repair test, when it is one of the
        // related tests, is the fix site: `check`, `explain` and the repair
        // card already name it, so every surface points at the same test.
        // Tests listed only as examined misses (#5344) supplied no oracle and
        // are never a fix site: a fix site claims "this test runs the change
        // and has this oracle".
        if finding.language == Some(LanguageId::Python)
            && finding.evidence.iter().any(|entry| {
                [
                    "suggested_test_file:",
                    "suggested_test_name:",
                    "suggested_test_line:",
                ]
                .iter()
                .any(|prefix| entry.starts_with(prefix))
            })
        {
            // A declared repair target cannot borrow another test's oracle
            // when its complete identity is missing or ambiguous.
            python_suggested_related_test(finding)
        } else if finding.language == Some(LanguageId::Perl) {
            perl_suggested_related_test(finding)
        } else {
            suggested_related_test(finding)
                .or_else(|| best_related_test(finding.oracle_related_tests()))
        }
    }
}

/// Resolve the Python producer's selected row once for cards and diagnostic
/// witnesses. Older declarations without a line still require one unique row.
pub(crate) fn python_suggested_related_test(finding: &Finding) -> Option<&RelatedTest> {
    if finding.language != Some(LanguageId::Python) {
        return None;
    }
    let evidence = |prefix: &str| {
        let mut values = finding
            .evidence
            .iter()
            .filter_map(|entry| entry.strip_prefix(prefix));
        let value = values.next()?.trim();
        (values.next().is_none() && !value.is_empty()).then_some(value)
    };
    let file = evidence("suggested_test_file:")?.replace('\\', "/");
    let name = evidence("suggested_test_name:")?;
    let line = if finding
        .evidence
        .iter()
        .any(|entry| entry.starts_with("suggested_test_line:"))
    {
        let line = evidence("suggested_test_line:")?.parse::<usize>().ok()?;
        if line == 0 {
            return None;
        }
        Some(line)
    } else {
        None
    };
    let mut matches = finding.oracle_related_tests().filter(|test| {
        test.name == name
            && display_path(&test.file).trim_start_matches("./") == file.trim_start_matches("./")
            && line.is_none_or(|line| test.line == line)
    });
    let selected = matches.next()?;
    matches.next().is_none().then_some(selected)
}

/// Resolve the Perl producer's complete declared test identity once for all
/// consumers. Missing, unknown or ambiguous declarations cannot borrow a
/// differently ranked test's location or oracle.
pub(crate) fn perl_suggested_related_test(finding: &Finding) -> Option<&RelatedTest> {
    if finding.language != Some(LanguageId::Perl) {
        return None;
    }
    let mut declarations = finding.evidence.iter().filter_map(|line| {
        line.strip_prefix("perl_suggested_test_location: ")
            .filter(|value| !value.is_empty())
    });
    let declaration = declarations.next()?;
    if declarations.next().is_some() {
        return None;
    }
    let mut matches = finding.oracle_related_tests().filter(|test| {
        // Normalize only the file. Test descriptions may themselves contain
        // backslashes, whitespace or `::`; their identity stays exact.
        let name_suffix = format!("::{}", test.name);
        declaration
            .strip_suffix(name_suffix.as_str())
            .is_some_and(|file| file.replace('\\', "/") == display_path(&test.file))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn suggested_related_test(finding: &Finding) -> Option<&RelatedTest> {
    let evidence = |prefix: &str| {
        finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let name = evidence("suggested_test_name: ")?;
    // The file, when the producer names one, disambiguates same-named tests.
    let file = evidence("suggested_test_file: ");
    // A proximity-only row is never the fix site, even when named (#5354).
    let mut matches = finding.oracle_related_tests().filter(|test| {
        is_call_bearing(test)
            && test.name == name
            && file.is_none_or(|file| test.file.to_string_lossy().replace('\\', "/") == file)
    });
    let first = matches.next()?;
    // Two related tests with the same identity are ambiguous: fall back.
    matches.next().is_none().then_some(first)
}

/// Whether a row may be a fix site: any relation except proximity alone.
/// This is weaker than `RelationReason::establishes_reach` (a name or import
/// affinity still qualifies); it only removes rows that share nothing with
/// the owner but a location or a token. Proximity-only links
/// (`same_test_file`, `same_module`, `weak_token_substring`) never run the
/// change, so naming one as the fix site would send the reader to an
/// unrelated test (#5354). Rows with no recorded relation (legacy producers)
/// stay eligible. The row's `miss` annotation never makes a row ineligible
/// here; it only orders eligible rows through `observation_tier` (`output/related_test_role_tests.rs`).
fn is_call_bearing(test: &RelatedTest) -> bool {
    test.relation_reason
        .is_none_or(|reason| !reason.is_proximity_only())
}

/// Whether a row's relation shows the test runs the owner
/// (`RelationReason::establishes_reach`: a direct call, a helper chain, a
/// followed re-export). Rows with no recorded relation count too. A name,
/// import or fixture affinity is still eligible as a fix site, but ranks
/// after every reaching row: otherwise a name-matched test with a stronger
/// oracle on other code would win over the test that calls the change, the
/// #5335 defect. The owner is treated as a function, so an assertion-target
/// affinity is a fallback here; that only orders candidates.
fn reaches_owner(test: &RelatedTest) -> bool {
    test.relation_reason
        .is_none_or(|reason| reason.establishes_reach(true))
}

/// Rows that reach the owner first, then rows whose assertion can observe the
/// change (#14454), then oracle strength, then relation confidence, over
/// call-bearing rows only; when none exists there is no fix
/// site rather than a nearby test.
fn best_related_test<'a>(
    related_tests: impl Iterator<Item = &'a RelatedTest>,
) -> Option<&'a RelatedTest> {
    // `min_by` over the reversed ranking keeps the earliest of equally
    // ranked rows: the producer lists related tests by relation priority, so
    // a tie resolves to the row `check` shows first, and the lens and the
    // hover open the same test.
    //
    // #14454: among rows of equal reach, a row whose assertion cannot observe
    // the change is never the fix site while another row can, however strong
    // its oracle. A row with no call path to the changed code reaches it
    // least of all, so it ranks below a direct caller whose assertion pins
    // only the success arm. The tier is the shared
    // `RelatedTest::observation_tier` rule (#14483).
    related_tests
        .filter(|test| is_call_bearing(test))
        .min_by(|left, right| {
            reaches_owner(right)
                .cmp(&reaches_owner(left))
                .then_with(|| right.observation_tier().cmp(&left.observation_tier()))
                .then_with(|| {
                    right
                        .oracle_strength
                        .rank()
                        .cmp(&left.oracle_strength.rank())
                })
                .then_with(|| {
                    left.relation_confidence
                        .map_or(3, |confidence| confidence.rank())
                        .cmp(
                            &right
                                .relation_confidence
                                .map_or(3, |confidence| confidence.rank()),
                        )
                })
        })
}

fn display_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn limitation(kind: &str, detail: &str) -> DiagnosticWitnessLimitation {
    DiagnosticWitnessLimitation {
        kind: kind.to_string(),
        detail: detail.to_string(),
    }
}

#[cfg(test)]
mod tests;
