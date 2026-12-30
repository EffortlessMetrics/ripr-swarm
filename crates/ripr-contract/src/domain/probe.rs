//! Probes for changed behavior and the static facts recorded about them:
//! probe family, delta kind, flow sinks, value facts and missing
//! discriminators.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::{
    ExposureClass, OracleKind, OracleStrength, ProbeId, RiprEvidence, SourceLocation, SymbolId,
};

/// The shape of changed behavior a probe stands for. Serialized as the
/// snake_case `family` token in JSON output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeFamily {
    /// `predicate`: a changed condition or comparison that decides a branch.
    Predicate,
    /// `return_value`: a changed value the function returns or computes.
    ReturnValue,
    /// `error_path`: a changed error path, such as an error return or raise.
    ErrorPath,
    /// `call_deletion`: a call site the diff removed.
    CallDeletion,
    /// `field_construction`: a changed field value in a constructed struct
    /// or object.
    FieldConstruction,
    /// `side_effect`: a changed effect outside the return value, such as a
    /// call made for its effect or a process exit code.
    SideEffect,
    /// `match_arm`: a changed match arm.
    MatchArm,
    /// `static_unknown`: a changed line whose behavior shape `ripr` could not
    /// classify.
    StaticUnknown,
}

impl ProbeFamily {
    /// Families `ripr check` resolves a stub route for: the stub producer
    /// either writes a test or names why it cannot. `static_unknown` has no
    /// seam to resolve.
    pub fn offers_stub_route(&self) -> bool {
        !matches!(self, ProbeFamily::StaticUnknown)
    }

    /// Inverse of [`ProbeFamily::as_str`] for projections that hold only the
    /// wire token (`ContextPacketProbe::family`). `None` for an unknown token.
    pub fn from_wire(token: &str) -> Option<Self> {
        Some(match token {
            "predicate" => ProbeFamily::Predicate,
            "return_value" => ProbeFamily::ReturnValue,
            "error_path" => ProbeFamily::ErrorPath,
            "call_deletion" => ProbeFamily::CallDeletion,
            "field_construction" => ProbeFamily::FieldConstruction,
            "side_effect" => ProbeFamily::SideEffect,
            "match_arm" => ProbeFamily::MatchArm,
            "static_unknown" => ProbeFamily::StaticUnknown,
            _ => return None,
        })
    }

    /// The snake_case wire token, as serialized in JSON output.
    pub fn as_str(&self) -> &'static str {
        match self {
            ProbeFamily::Predicate => "predicate",
            ProbeFamily::ReturnValue => "return_value",
            ProbeFamily::ErrorPath => "error_path",
            ProbeFamily::CallDeletion => "call_deletion",
            ProbeFamily::FieldConstruction => "field_construction",
            ProbeFamily::SideEffect => "side_effect",
            ProbeFamily::MatchArm => "match_arm",
            ProbeFamily::StaticUnknown => "static_unknown",
        }
    }
}

/// What kind of difference a probe's change makes. Serialized as the
/// snake_case `delta` token in JSON output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaKind {
    /// `value`: a different value is produced.
    Value,
    /// `control`: a different branch or path is taken.
    Control,
    /// `effect`: a different effect happens outside the returned value.
    Effect,
    /// `unknown`: the kind of difference is not known.
    Unknown,
}

impl DeltaKind {
    /// The snake_case wire token, as serialized in JSON output.
    pub fn as_str(&self) -> &'static str {
        match self {
            DeltaKind::Value => "value",
            DeltaKind::Control => "control",
            DeltaKind::Effect => "effect",
            DeltaKind::Unknown => "unknown",
        }
    }
}

/// Why static analysis stopped short for a finding. Serialized as snake_case
/// tokens in `stop_reasons`. RIPR-SPEC-0411 lists each value's role and
/// current producer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// `max_depth_reached`: reserved wire value; not emitted today.
    MaxDepthReached,
    /// `external_crate_boundary`: reserved wire value; not emitted today.
    ExternalCrateBoundary,
    /// `dynamic_dispatch_unresolved`: the path goes through a dynamic call
    /// `ripr` cannot resolve statically.
    DynamicDispatchUnresolved,
    /// `proc_macro_opaque`: heuristic annotation. The changed expression
    /// contains a macro call (`name!(`) whose expansion `ripr` does not see.
    ProcMacroOpaque,
    /// `fixture_opaque`: heuristic annotation. A related test mentions a
    /// fixture, builder, or generator, so its inputs may come from values
    /// `ripr` does not evaluate.
    FixtureOpaque,
    /// `feature_unknown`: reserved wire value; not emitted today.
    FeatureUnknown,
    /// `async_boundary_opaque`: heuristic annotation. The changed expression
    /// names `async`, `spawn`, or `await`, so the path may cross a task
    /// boundary `ripr` does not follow. A name match alone does not mean a
    /// boundary is crossed.
    AsyncBoundaryOpaque,
    /// `no_changed_rust_line`: heuristic annotation. `ripr` could not place
    /// the changed line inside a Rust function it analyzes.
    NoChangedRustLine,
    /// `infection_evidence_unknown`: added when a finding is
    /// `infection_unknown` and has no more specific reason.
    InfectionEvidenceUnknown,
    /// `propagation_evidence_unknown`: added when a finding is
    /// `propagation_unknown` and has no more specific reason.
    PropagationEvidenceUnknown,
    /// `static_probe_unknown`: added when a finding is `static_unknown` and
    /// has no more specific reason.
    StaticProbeUnknown,
    /// Reach through internal calls is unresolved. A bounded walk may retain
    /// a candidate path (RIPR-SPEC-0114), but an unmodeled private-member
    /// boundary establishes no path either way (RIPR-SPEC-0243).
    TransitiveReachUnresolved,
    /// A Rust reach walk found a candidate test entry path that stops at a
    /// same-repo macro invocation whose definition lexically names the changed
    /// owner. ripr does not expand the macro; classification stays
    /// `no_static_path`. See RIPR-SPEC-0117.
    MacroReachUnresolved,
    /// ripr could not establish the evidence a gap claim needs (today, that
    /// the refused related assertions do not run), so the finding is an
    /// unknown rather than a gap. A `static_limit_kind` names the missing
    /// link. See RIPR-SPEC-0240.
    GapEvidenceUnresolved,
    /// A helper-chain uniqueness stop that tests enter: ripr saw a call of
    /// the ambiguous name but cannot bind it to one workspace function.
    /// Classification is `static_unknown`. See RIPR-SPEC-0159 / #7272.
    HelperIdentityUnresolved,
    /// The change involves a potential compile-time assertion. A violation
    /// can prevent a build that evaluates the assertion. Classification
    /// stays `static_unknown` (#11547).
    CompileTimeInvariant,
    /// The changed code states an unsafe contract the compiler does not
    /// check: an `unsafe fn` (callers now carry a safety obligation) or an
    /// unchecked assumption (`unreachable_unchecked`, `assert_unchecked`).
    /// A safe-code test cannot discharge it. The boundary's own finding
    /// stays `static_unknown`, never `exposed` (#11549). A classified finding
    /// that replaced that boundary on its line carries the reason as a note,
    /// with the class its own evidence gives (#16302).
    UnsafeObligation,
}

impl StopReason {
    /// The snake_case wire token, as serialized in JSON output.
    pub fn as_str(&self) -> &'static str {
        match self {
            StopReason::MaxDepthReached => "max_depth_reached",
            StopReason::ExternalCrateBoundary => "external_crate_boundary",
            StopReason::DynamicDispatchUnresolved => "dynamic_dispatch_unresolved",
            StopReason::ProcMacroOpaque => "proc_macro_opaque",
            StopReason::FixtureOpaque => "fixture_opaque",
            StopReason::FeatureUnknown => "feature_unknown",
            StopReason::AsyncBoundaryOpaque => "async_boundary_opaque",
            StopReason::NoChangedRustLine => "no_changed_rust_line",
            StopReason::InfectionEvidenceUnknown => "infection_evidence_unknown",
            StopReason::PropagationEvidenceUnknown => "propagation_evidence_unknown",
            StopReason::StaticProbeUnknown => "static_probe_unknown",
            StopReason::TransitiveReachUnresolved => "transitive_reach_unresolved",
            StopReason::MacroReachUnresolved => "macro_reach_unresolved",
            StopReason::GapEvidenceUnresolved => "gap_evidence_unresolved",
            StopReason::HelperIdentityUnresolved => "helper_identity_unresolved",
            StopReason::CompileTimeInvariant => "compile_time_invariant",
            StopReason::UnsafeObligation => "unsafe_obligation",
        }
    }

    /// Plain-English gloss for human output (#4323). The snake_case token
    /// stays the machine identity; this says why the static path stopped. Each
    /// gloss names a limit of ripr's model, never a coverage or runtime claim.
    /// Reasons produced by a lexical heuristic (`FixtureOpaque`,
    /// `AsyncBoundaryOpaque`) say "mentions ... may", not a confirmed fact.
    pub fn describe(&self) -> &'static str {
        match self {
            StopReason::MaxDepthReached => {
                "the bounded call walk reached its depth limit before finding a test"
            }
            StopReason::ExternalCrateBoundary => {
                "the path crosses into another crate, which ripr does not analyze"
            }
            StopReason::DynamicDispatchUnresolved => {
                "the path goes through a dynamic call ripr cannot resolve statically"
            }
            StopReason::ProcMacroOpaque => {
                "the changed expression contains a macro call whose expansion ripr does not see"
            }
            StopReason::FixtureOpaque => {
                "a related test mentions a fixture, builder, or generator, so its inputs may \
                 come from values ripr does not evaluate"
            }
            StopReason::FeatureUnknown => {
                "the code depends on a Cargo feature or cfg ripr could not resolve"
            }
            StopReason::AsyncBoundaryOpaque => {
                "the changed expression mentions async, spawn, or await, so the path may cross \
                 a task boundary ripr does not follow"
            }
            StopReason::NoChangedRustLine => {
                "ripr could not place the changed line inside a Rust function it analyzes"
            }
            StopReason::InfectionEvidenceUnknown => {
                "ripr could not tell whether a test input reaches a value that makes the \
                 change matter"
            }
            StopReason::PropagationEvidenceUnknown => {
                "ripr could not tell whether the changed value flows to something a test \
                 observes"
            }
            StopReason::StaticProbeUnknown => {
                "ripr could not model this change well enough to classify it"
            }
            StopReason::TransitiveReachUnresolved => {
                "ripr could not establish whether a test reaches this change through internal calls"
            }
            StopReason::MacroReachUnresolved => {
                "a candidate test path stops at a same-repo macro ripr does not expand"
            }
            StopReason::GapEvidenceUnresolved => {
                "ripr could not establish the evidence a gap needs for this change, so it does \
                 not claim one"
            }
            StopReason::HelperIdentityUnresolved => {
                "ripr cannot tell which workspace function a test call names because that name \
                 is not unique"
            }
            StopReason::CompileTimeInvariant => {
                "the change involves a possible compile-time assertion, and a violation can prevent \
                 builds that evaluate it"
            }
            StopReason::UnsafeObligation => {
                "the change adds or alters an unsafe contract (an unsafe function or an \
                 unchecked assumption) that safe test code cannot discharge"
            }
        }
    }

    /// The generic stop reason for an unknown class: `infection_evidence_unknown`,
    /// `propagation_evidence_unknown` or `static_probe_unknown` for the
    /// matching `*_unknown` class, and `None` for every other class. The
    /// classifier adds it when an unknown finding has no more specific stop
    /// reason.
    pub fn for_unknown_class(class: &ExposureClass) -> Option<Self> {
        match class {
            ExposureClass::InfectionUnknown => Some(StopReason::InfectionEvidenceUnknown),
            ExposureClass::PropagationUnknown => Some(StopReason::PropagationEvidenceUnknown),
            ExposureClass::StaticUnknown => Some(StopReason::StaticProbeUnknown),
            _ => None,
        }
    }
}

/// One behavior that ripr checks the tests against: a source location, the
/// family of behavior there, and what a test would need to observe to notice
/// a change in it.
///
/// Most diff probes sit on a changed line. Some sit on an unchanged use of a
/// changed value, such as a predicate that reads a changed binding, and
/// repo-mode probes cover existing code with no diff at all.
///
/// A probe is static evidence. It names where the behavior is and what kind
/// of oracle could discriminate it; it makes no claim about any runtime
/// mutation outcome for the line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    /// Identifier for this probe within one run. A [`Finding`] built from the
    /// probe reuses it as the finding id.
    pub id: ProbeId,
    /// Where the probed source is. For a diff probe the line is the new-file
    /// (head-side) coordinate, also for a removed line.
    pub location: SourceLocation,
    /// The function or other owner that contains the probed source, when one
    /// was found. `None` otherwise, including for a line of a function the
    /// diff removed entirely.
    pub owner: Option<SymbolId>,
    /// What kind of behavior this probe is about.
    pub family: ProbeFamily,
    /// What kind of program delta the family implies.
    pub delta: DeltaKind,
    /// Base-side text of the change, when the producer has one. `None` for a
    /// purely added line and for probes with no base side, such as repo-mode
    /// probes.
    pub before: Option<String>,
    /// Head-side text of the change or of the probed source, when the
    /// producer has one. `None` for a removed-only line.
    pub after: Option<String>,
    /// The old line's `if`/`while` condition, when `before` is the whole old
    /// line and `after` is the condition of the same head on the new line
    /// (#15420). The producer sets it from both lines; `None` whenever that
    /// pairing is not established. Display evidence only: `before` is
    /// unchanged and no classifier reads this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_condition: Option<String>,
    /// The source expression the probe is about, as the producer read it. For
    /// a probe on a changed line this is the trimmed line; a probe placed on
    /// another site carries that site's expression.
    pub expression: String,
    /// Places a test could observe this change, such as `return value` or
    /// `field:<name>`. Empty when none are named.
    pub expected_sinks: Vec<String>,
    /// Oracle shapes that would discriminate this change, such as
    /// `exact error variant assertion`. Empty when none are named.
    pub required_oracles: Vec<String>,
}

impl Probe {
    /// The name of the `const` or `static` item this probe's changed line
    /// declares, for a `static_unknown` probe. A changed constant has no seam
    /// of its own, so `ripr check` routes it to the functions that consume it.
    pub fn changed_const_name(&self) -> Option<&str> {
        if self.family != ProbeFamily::StaticUnknown {
            return None;
        }
        declared_const_name(&self.expression)
    }

    /// Whether `ripr check` resolves a stub route for this probe.
    pub fn offers_stub_route(&self) -> bool {
        self.family.offers_stub_route() || self.changed_const_name().is_some()
    }
}

/// The name of the `const` or `static` item a changed line declares
/// (`pub const GREETING: &str = "hi";` names `GREETING`), when the line holds
/// its initializer. Shared by the static-unknown const probe and the #11400
/// reader retarget, so both read one declaration rule.
pub fn declared_const_name(expression: &str) -> Option<&str> {
    let mut rest = expression.trim_start();
    if let Some(after_pub) = rest.strip_prefix("pub") {
        rest = after_pub.trim_start();
        if rest.starts_with('(') {
            rest = rest[rest.find(')')? + 1..].trim_start();
        }
    }
    rest = rest
        .strip_prefix("const ")
        .or_else(|| rest.strip_prefix("static "))?
        .trim_start();
    rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..end];
    let declaration = rest[end..].trim_start();
    // An initializer on the line separates an item from a generics or
    // parameter continuation line such as `const N: usize,`.
    let named_item = !name.is_empty()
        && name != "_"
        && declaration.starts_with(':')
        && declaration.contains('=');
    named_item.then_some(name)
}

/// Where a changed value appears to become observable. Serialized as the
/// snake_case token that [`FlowSinkKind::as_str`] returns.
///
/// The side-effect kinds (`event_call`, `state_write`, `persistence`,
/// `log_message`, `config_change`) refine the generic `call_effect` when
/// syntax-first analysis can name them; `call_effect` stays the fallback for
/// other observable calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowSinkKind {
    /// `return_value`: the value the owner returns.
    ReturnValue,
    /// `error_variant`: an error the owner returns or constructs.
    ErrorVariant,
    /// `struct_field`: a field of a constructed value.
    StructField,
    /// `event_call`: an event or outbound call.
    EventCall,
    /// `state_write`: a write to state outside the expression.
    StateWrite,
    /// `persistence`: a persistence write.
    Persistence,
    /// `log_message`: a log message.
    LogMessage,
    /// `config_change`: a configuration change.
    ConfigChange,
    /// `call_effect`: some other observable call.
    CallEffect,
    /// `match_arm`: the result of a match arm.
    MatchArm,
    /// `unknown`: no sink was identified.
    Unknown,
}

impl FlowSinkKind {
    /// The snake_case wire token for this kind.
    pub fn as_str(&self) -> &'static str {
        match self {
            FlowSinkKind::ReturnValue => "return_value",
            FlowSinkKind::ErrorVariant => "error_variant",
            FlowSinkKind::StructField => "struct_field",
            FlowSinkKind::EventCall => "event_call",
            FlowSinkKind::StateWrite => "state_write",
            FlowSinkKind::Persistence => "persistence",
            FlowSinkKind::LogMessage => "log_message",
            FlowSinkKind::ConfigChange => "config_change",
            FlowSinkKind::CallEffect => "call_effect",
            FlowSinkKind::MatchArm => "match_arm",
            FlowSinkKind::Unknown => "unknown",
        }
    }

    /// A short human-readable name for this kind, such as `returned value`.
    pub fn label(&self) -> &'static str {
        match self {
            FlowSinkKind::ReturnValue => "returned value",
            FlowSinkKind::ErrorVariant => "error variant",
            FlowSinkKind::StructField => "constructed field",
            FlowSinkKind::EventCall => "event or outbound call",
            FlowSinkKind::StateWrite => "state write",
            FlowSinkKind::Persistence => "persistence write",
            FlowSinkKind::LogMessage => "log message",
            FlowSinkKind::ConfigChange => "configuration change",
            FlowSinkKind::CallEffect => "call effect",
            FlowSinkKind::MatchArm => "match arm result",
            FlowSinkKind::Unknown => "unknown sink",
        }
    }
}

/// One place a changed value appears to flow to, read statically from the
/// changed source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowSinkFact {
    /// What kind of sink this is.
    pub kind: FlowSinkKind,
    /// The source text of the sink, such as the returned expression.
    pub text: String,
    /// The source line of the sink.
    pub line: usize,
    /// The owner whose sink this is, when the producer named one.
    pub owner: Option<SymbolId>,
}

/// Where in test source a [`ValueFact`] value was found. Serialized as the
/// snake_case token that [`ValueContext::as_str`] returns. It records the
/// value's origin, not an execution state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueContext {
    /// `function_argument`: an argument to a call.
    FunctionArgument,
    /// `assertion_argument`: an argument to an assertion.
    AssertionArgument,
    /// `builder_method`: an argument to a builder-style method.
    BuilderMethod,
    /// `table_row`: a row of a table-driven test.
    TableRow,
    /// `enum_variant`: an enum variant path. Ambiguous all-caps paths also
    /// stay here rather than in `constant`.
    EnumVariant,
    /// A qualified path whose spelling establishes a constant (`u64::MAX`,
    /// `crate::KIB`), not an enum variant (#5357).
    Constant,
    /// `return_value`: a value in a return position.
    ReturnValue,
    /// `unknown`: the origin was not identified.
    Unknown,
}

impl ValueContext {
    /// The snake_case wire token for this context.
    pub fn as_str(&self) -> &'static str {
        match self {
            ValueContext::FunctionArgument => "function_argument",
            ValueContext::AssertionArgument => "assertion_argument",
            ValueContext::BuilderMethod => "builder_method",
            ValueContext::TableRow => "table_row",
            ValueContext::EnumVariant => "enum_variant",
            ValueContext::Constant => "constant",
            ValueContext::ReturnValue => "return_value",
            ValueContext::Unknown => "unknown",
        }
    }
}

/// A value found or statically derived from test source.
///
/// This fact does not establish assertion execution, oracle admission or
/// observation of the changed behavior. It can retain values from refused
/// assertions and bounded static value-transfer expressions. `context` records
/// the source/value origin, not an execution state.
///
/// The `text` field holds retained source or value-transfer provenance. The
/// JSON renderer deduplicates shared text into the finding-level
/// `assertion_texts` map keyed by line number. Per-value objects retain optional
/// `provenance` when their text differs from that shared entry; otherwise
/// consumers recover it via `finding.assertion_texts[line.to_string()]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueFact {
    /// The test source line the value was read from.
    pub line: usize,
    /// Retained source or value-transfer provenance for the value.
    pub text: String,
    /// The value itself, such as `amount = 50`.
    pub value: String,
    /// Where in test source the value was found.
    pub context: ValueContext,
}

/// Whether a missing-discriminator recommendation names an equality input
/// boundary, the activating domain of a guard, or some other shape. The
/// consumers that used to string-match `==` in [`MissingDiscriminatorFact`]
/// value (the predicate decision suppression, the predicate infection
/// summary, [`input_boundary_fact`]) read this instead, so a new fact shape
/// cannot silently fall into the equality reading (#12414).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscriminatorShape {
    /// The equality input boundary a changed comparison sits on:
    /// `left == right`, the input no related test supplies
    /// (`classify::activation::missing_boundary_discriminator`).
    Boundary,
    /// The activating domain of a guard: `if <parameter> <op> <bound>`, the
    /// region no related test's input enters (RIPR-SPEC-0263, and the
    /// inserted-guard route of #12414).
    GuardDomain,
    /// Any other recommendation (an unselected arm, an exact assertion, a
    /// named value). No consumer selects it by equality or guard shape.
    Other,
}

/// A discriminating input or check that no related test was seen to supply,
/// such as an equality boundary value. Static evidence only: it names what
/// the analysis did not find, not a runtime result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingDiscriminatorFact {
    /// The missing discriminator, such as `amount == discount_threshold`.
    pub value: String,
    /// Why the analysis reports it missing.
    pub reason: String,
    /// The sink the missing discriminator would be observed through, when
    /// known.
    pub flow_sink: Option<FlowSinkFact>,
    /// The concrete drafted boundary call for the equality boundary this
    /// fact names, when the analyzer's static model can pin the boundary
    /// input from the related tests' own call rows. `expected` stays `None`
    /// when the owner's returned expression does not fold at that input;
    /// the rendered assertion then keeps its `/* expected */` placeholder.
    /// This is a static draft: ripr has not run or verified anything, and
    /// the developer confirms the expected value before relying on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafted_boundary: Option<DraftedBoundaryAssertion>,
    /// What the recommendation names. No serde default: a cached fact or
    /// persisted evidence written before the field existed must fail to
    /// decode rather than silently re-read as the wrong shape, mirroring the
    /// `statically_contradicted_related_tests` precedent (#9110); the seam
    /// cache schema versions bump with this field.
    pub shape: DiscriminatorShape,
}

/// The owner-call argument texts a drafted boundary assertion passes, plus
/// the statically folded expected value when the analyzer's bounded integer
/// fold derives one. Argument texts are plain integer literals, so the
/// drafted call is paste-ready; the expected value is a fold of the current
/// behavior, not an observed or verified result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftedBoundaryAssertion {
    /// The owner-call argument texts, as plain integer literals.
    pub arguments: Vec<String>,
    /// The statically folded expected value, when the fold derives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
}

impl MissingDiscriminatorFact {
    /// The fact for an emitters whose recommendation is spelled
    /// `left == right` only sometimes (the syntax-first language previews,
    /// the bun bridge, the Perl preview): the value keeps the equality
    /// reading exactly when it is equality-spelled, the same rule the
    /// `==`-string readers applied before the typed shape existed (#12414).
    /// Emitters whose value format is fixed use the shape field directly.
    pub fn equality_spelled(
        value: String,
        reason: String,
        flow_sink: Option<FlowSinkFact>,
    ) -> Self {
        let shape = if value.contains(" == ") {
            DiscriminatorShape::Boundary
        } else {
            DiscriminatorShape::Other
        };
        Self {
            value,
            reason,
            flow_sink,
            shape,
            drafted_boundary: None,
        }
    }
}

/// Opens the reason of a match-arm missing discriminator that names an arm
/// no related test's input selects (RIPR-SPEC-0229). Shared so the analyzer
/// that writes it and the miss renderer that reads it agree.
pub const ARM_UNSELECTED_REASON_PREFIX: &str = "No related test call selects arm";

/// Opens the reason of a side-effect, call-deletion, error-path or
/// error-variant return-value missing discriminator that names an enclosing `if` no related test's input enters
/// (RIPR-SPEC-0263). Shared like [`ARM_UNSELECTED_REASON_PREFIX`].
pub const GUARD_UNENTERED_REASON_PREFIX: &str = "No related test call enters guard";

/// Whether a missing-discriminator reason names an input no related test
/// supplies at all: an arm no input selects (RIPR-SPEC-0229) or a guard no
/// input enters (RIPR-SPEC-0263). Such a probe never runs under the tests.
pub fn is_unselected_input_reason(reason: &str) -> bool {
    reason.starts_with(ARM_UNSELECTED_REASON_PREFIX)
        || reason.starts_with(GUARD_UNENTERED_REASON_PREFIX)
}

/// The missing discriminator that names an input no test supplies: for a
/// predicate probe the boundary `left == right` it never reaches
/// (`classify::activation::missing_boundary_discriminator`), for a match-arm
/// probe the arm no test input selects, and for a side-effect,
/// call-deletion, error-path or error-variant return-value probe the
/// enclosing `if` no test input enters. Error-variant and field facts name
/// an assertion that is missing instead.
pub fn input_boundary_fact<'a>(
    facts: &'a [MissingDiscriminatorFact],
    family: &ProbeFamily,
) -> Option<&'a MissingDiscriminatorFact> {
    let boundary = |facts: &'a [MissingDiscriminatorFact]| {
        facts
            .iter()
            .find(|fact| fact.shape == DiscriminatorShape::Boundary)
    };
    let guard = |facts: &'a [MissingDiscriminatorFact]| {
        facts
            .iter()
            .find(|fact| fact.shape == DiscriminatorShape::GuardDomain)
    };
    match family {
        // A returned bare comparison reads the same boundary (#9094); no
        // other return-value fact is spelled `left == right`.
        // An inserted predicate names its guard domain instead (#12414).
        ProbeFamily::Predicate => boundary(facts).or_else(|| guard(facts)),
        // A returned error variant under an unentered `if` reads the guard
        // (#11147), after the bare-comparison reading above.
        ProbeFamily::ReturnValue => boundary(facts).or_else(|| guard(facts)),
        ProbeFamily::MatchArm => facts
            .iter()
            .find(|fact| fact.reason.starts_with(ARM_UNSELECTED_REASON_PREFIX)),
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion | ProbeFamily::ErrorPath => facts
            .iter()
            .find(|fact| fact.reason.starts_with(GUARD_UNENTERED_REASON_PREFIX)),
        _ => None,
    }
}

/// Row-local exact-discriminator support for #5575: typed value/field/error/effect
/// facts only, never input-activation gaps (guard unentered, unselected arm).
pub fn row_exact_discriminator_fact<'a>(
    facts: &'a [MissingDiscriminatorFact],
    family: &ProbeFamily,
) -> Option<&'a MissingDiscriminatorFact> {
    let boundary = input_boundary_fact(facts, family);
    facts.iter().find(|fact| {
        !is_unselected_input_reason(&fact.reason)
            && boundary.is_none_or(|boundary| !std::ptr::eq(*fact, boundary))
    })
}

/// The missing discriminator that names an exact assertion no test makes
/// (an error variant or a constructed field): the first fact that is not the
/// predicate input boundary.
pub fn exact_assertion_fact<'a>(
    facts: &'a [MissingDiscriminatorFact],
    family: &ProbeFamily,
) -> Option<&'a MissingDiscriminatorFact> {
    let boundary = input_boundary_fact(facts, family);
    facts
        .iter()
        .find(|fact| boundary.is_none_or(|boundary| !std::ptr::eq(*fact, boundary)))
}

/// Prefix the classifier puts on the value-shaped entries of `Finding.missing`.
///
/// The field mixes value-shaped entries (`Missing check value: X`,
/// built from a [`MissingDiscriminatorFact`]) with prose entries ("No strong
/// discriminator was detected"), so consumers that already print a
/// "Missing discriminator" label must strip this prefix to avoid restating it.
/// Shared here because the classifier writes it and the renderers read it.
///
/// Crate-private: this is an internal formatting convention, not a contract
/// embedders may bind to. `lib.rs` re-exports `pub mod domain`, so a `pub`
/// constant here would publish the exact wording as library API.
pub const MISSING_DISCRIMINATOR_VALUE_PREFIX: &str = "Missing check value: ";

/// Reach-summary suffix for an owner no source, test or doc in the workspace
/// names (RIPR-SPEC-0219). The verdict corpus keys on this wording, and
/// [`Finding::is_unreferenced_no_static_path`] reads it back (#14820).
pub const UNREFERENCED_IN_WORKSPACE: &str = "(unreferenced in workspace)";

/// The identity parts behind a finding's `canonical_gap_id`: a stable,
/// language-qualified name for a behavioral gap that does not rely on line
/// numbers alone. The parts are an identity, not a claim that the gap is
/// established. Producers fill some parts in their own way; for example the
/// Perl projection stores the selected assertion shape as `probe_kind`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingCanonicalGap {
    /// The canonical gap id. Its shape depends on the producer: Rust and
    /// Python spell the parts out
    /// (`gap:<language>:<path>:<owner>:<behavior_kind>:<probe_kind>:<normalized_discriminator>`),
    /// while Perl uses a hash of them (`gap:perl:<hash>`).
    pub id: String,
    /// The language token in the id, such as `rust` or `python`.
    pub language: String,
    /// The file the gap is in.
    pub file: String,
    /// The owner the gap belongs to.
    pub owner: String,
    /// The kind of behavior the gap is about.
    pub behavior_kind: String,
    /// The probe-kind part of the identity, as the producer fills it.
    pub probe_kind: String,
    /// The discriminator the gap is keyed on, in normalized form.
    pub normalized_discriminator: String,
}

/// Values that related tests were seen to use, as call inputs or assertion
/// arguments, and discriminators that no related test was seen to supply.
/// Static evidence read from test source, not execution.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivationEvidence {
    /// Historical field name for source values; see ValueFact's non-execution
    /// contract. Oracle observation remains a separate admitted stage.
    pub observed_values: Vec<ValueFact>,
    /// Discriminating values or checks no related test was seen to supply.
    pub missing_discriminators: Vec<MissingDiscriminatorFact>,
}

/// Next-step text for a finding whose related test has a strong check that
/// ripr cannot tie to the changed line. The TypeScript classifier writes it
/// and the preview card reads it, so both stay in step (#12463).
pub const STRONG_CHECK_UNTIED_NEXT_STEP: &str = "TypeScript preview advisory: the related test's check is already strong, but ripr cannot tie it to the changed line; check by hand whether that test already notices this change, and only if it does not, exercise the changed branch with an input that flips it. No actionable repair packet is emitted until the target shape is explicit.";

/// One test related by ripr to a finding's changed behavior, with the
/// assertion it uses. Relating a test is static evidence; it does not mean the test runs
/// the changed code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedTest {
    /// The test's name.
    pub name: String,
    /// The file the test is in.
    pub file: PathBuf,
    /// The line the test starts on.
    pub line: usize,
    /// Assertion text from this test, when ripr kept one. For a row listed
    /// only to show an examined test, it is the first assertion, kept so a
    /// reader can check the claim even though it supplies no oracle.
    pub oracle: Option<String>,
    /// What kind of oracle the assertion is.
    pub oracle_kind: OracleKind,
    /// How strongly the oracle could discriminate the change.
    pub oracle_strength: OracleStrength,
    /// Why this test was related to the probe. `None` when the match origin
    /// is unknown (legacy callers). `Some` for all diff-check findings that
    /// go through `classify/related_tests.rs`.
    pub relation_reason: Option<crate::domain::RelationReason>,
    /// Confidence that this test grips the changed behavior. `None` when
    /// `relation_reason` is `None`. Derived from `relation_reason` when set.
    pub relation_confidence: Option<crate::domain::RelationConfidence>,
    /// Why this test does not catch the changed behavior, when ripr can say.
    /// `None` for a test whose oracle supports the finding's class, and for
    /// findings from producers that do not record it. Explanation only: no
    /// decision helper reads this field except the refused-assertion exception
    /// of the opaque assertion-macro limit (`AssertionNotCredited`, RIPR-SPEC-0120,
    /// #9644); row eligibility is [`Self::role`] (#5563). Display pickers read
    /// it through [`Self::observation_tier`] to choose which row to name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss: Option<RelatedTestMiss>,
    /// Whether this row belonged to the legacy decision set or was retained
    /// only so an examined test can be listed (#5563). Independent of `miss`:
    /// any miss value may be attached to a row of either role without
    /// changing which decision paths consume it. Absent in older artifacts,
    /// which read as `contributing` (every row they carry was part of that
    /// artifact's decision set).
    #[serde(default, skip_serializing_if = "RelatedTestRole::is_contributing")]
    pub role: RelatedTestRole,
    /// The one typed fact the producer established for **this row** that
    /// backs a `missing_input` or `missing_exact_assertion` miss (#5564), or
    /// the conditional construct every refusal of an `assertion_inert` row
    /// names (#15337).
    /// `None` when the producer could not establish row ownership; renderers
    /// then use generic wording and never borrow a finding-wide
    /// `missing_discriminators` entry. Evidence only: no decision reads it
    /// and it is not part of finding identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_support: Option<RelatedTestMissSupport>,
}

/// Row-owned supporting fact for a discriminator-backed [`RelatedTestMiss`]
/// (#5564). Semantic data, not prose: the shared renderer chooses the wording
/// from the miss, the finding's probe family and this record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedTestMissSupport {
    /// The value or boundary the row misses (`amount == threshold`).
    pub value: String,
    /// The sink the fact was established against, when the producer knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_sink: Option<FlowSinkFact>,
}

impl RelatedTestMissSupport {
    /// Support carrying the value and sink of a discriminator fact the
    /// producer has established applies to the row it attaches this to.
    pub fn from_fact(fact: &MissingDiscriminatorFact) -> Self {
        Self {
            value: fact.value.clone(),
            flow_sink: fact.flow_sink.clone(),
        }
    }
}

/// The decision role of one related-test row, separate from why it is listed
/// (`relation_reason`) and why it misses the changed behavior (`miss`).
///
/// Registered in `policy/output_contracts.txt` and documented in
/// `docs/OUTPUT_SCHEMA.md`. Not runtime execution evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelatedTestRole {
    /// The row is part of the decision set gates, fix-site selection and
    /// repair routing read. The compatibility default.
    #[default]
    Contributing,
    /// The row was retained only to show an examined test whose assertions
    /// matched nothing; decision paths skip it.
    ExaminedOnly,
}

impl RelatedTestRole {
    /// The snake_case wire token for this role.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contributing => "contributing",
            Self::ExaminedOnly => "examined_only",
        }
    }

    /// `serde` skip predicate: the default role is not serialized.
    pub fn is_contributing(&self) -> bool {
        matches!(self, Self::Contributing)
    }
}

impl RelatedTest {
    /// True for a row in the decision set. Reads the explicit [`RelatedTestRole`],
    /// never `miss`.
    pub fn is_contributing(&self) -> bool {
        self.role.is_contributing()
    }

    /// True for a test ripr examined whose assertions it matched against the
    /// changed behavior and found none that apply. Such a test is listed as
    /// evidence, but it supplied no oracle row, so gates that ask "did any
    /// related test survive oracle matching" must skip it. Reads the explicit
    /// role, never `miss`.
    pub fn is_examined_only(&self) -> bool {
        !self.is_contributing()
    }

    /// How well this row can observe the changed behavior, for every picker
    /// that names one related test to open or edit (#14454, #14483). It reads
    /// only the producer's recorded miss, the one owner of whether a row
    /// reaches the change (a proximity relation can still reach the owner
    /// through a helper and credit exposure). Higher is better:
    /// - `0`: [`RelatedTestMiss::NoCallPath`], no established path to the
    ///   change;
    /// - `1`: [`RelatedTestMiss::AssertionNotObserving`], the test runs the
    ///   change but its assertion pins something the change cannot move;
    /// - `2`: every other row. That includes `no_assertion`, whose contract
    ///   (RIPR-SPEC-0224) requires an established path, so the row is where
    ///   the missing assertion goes; its `none` strength already ranks it
    ///   last where strength decides. A producer that sets it on a row with
    ///   no established path (#14808) lets that row lead first-row pickers.
    ///   Also in `2` are the strength
    ///   misses (`weak_assertion`, `missing_input`, `missing_exact_assertion`)
    ///   and the unknown-edge misses (`observation_unconfirmed`,
    ///   `assertion_not_credited`, `assertion_inert`,
    ///   `assertion_admission_unproven`), which record an observation ripr
    ///   could not establish, not one that is absent (#5508).
    ///
    /// Display row selection only: no class, gate or credit reads it.
    pub fn observation_tier(&self) -> u8 {
        match self.miss {
            Some(RelatedTestMiss::NoCallPath) => 0,
            Some(RelatedTestMiss::AssertionNotObserving) => 1,
            _ => 2,
        }
    }
}

/// The first row of the best [`RelatedTest::observation_tier`], keeping the
/// listed order within that tier. The one observing-first rule for pickers
/// that otherwise take the first listed row (#14483).
pub fn first_observing_related_test(tests: &[RelatedTest]) -> Option<&RelatedTest> {
    // `min_by_key` keeps the first of equal keys.
    tests
        .iter()
        .min_by_key(|test| std::cmp::Reverse(test.observation_tier()))
}

/// Why one examined test would not notice the changed behavior being wrong.
///
/// Each value names a concrete, checkable fact about the test so a reader can
/// open it and agree or disagree. Registered in `policy/output_contracts.txt`
/// and documented in `docs/OUTPUT_SCHEMA.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelatedTestMiss {
    /// Linked by name or file location only; no call from the test to the
    /// changed code was found.
    NoCallPath,
    /// The test contains no assertion ripr recognizes.
    NoAssertion,
    /// The test asserts, but none of its assertions observe the changed value,
    /// error, field, or effect.
    AssertionNotObserving,
    /// The test has an assertion ripr declined to credit because it could not
    /// establish that the assertion runs or what the macro binds to.
    /// Legacy token; producers split this into [`Self::AssertionInert`] and
    /// [`Self::AssertionAdmissionUnproven`] (#5446). Retained for older artifacts.
    AssertionNotCredited,
    /// The test's assertion has a shape that can keep it from running as a
    /// standard check here (for example a shadowed macro, an opaque macro
    /// that may exit early, or a path that may be inactive). A real-gap class
    /// under RIPR-SPEC-0240, not proof that the assertion never runs.
    AssertionInert,
    /// ripr could not establish whether the assertion runs as a standard check;
    /// an analyzer limit, not a confirmed gap (RIPR-SPEC-0221).
    AssertionAdmissionUnproven,
    /// The assertion observes the behavior only weakly (for example
    /// `is_ok()` or a smoke check), so it cannot tell the old value from the
    /// new one.
    WeakAssertion,
    /// The assertion observes the behavior, but no test input reaches the
    /// value that separates the old behavior from the new one.
    MissingInput,
    /// The assertion observes the behavior, but none pins the exact value the
    /// change alters (an error variant or a constructed field), so a wrong
    /// value of the same shape still passes.
    MissingExactAssertion,
    /// The assertion has the right shape, but ripr could not confirm that it
    /// observes this change rather than a sibling value (Rust: its text never
    /// names the changed expression; Perl: the packet establishes no sink
    /// alignment). An unknown, not an established miss.
    ObservationUnconfirmed,
}

impl RelatedTestMiss {
    /// The snake_case wire token for this miss.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoCallPath => "no_call_path",
            Self::NoAssertion => "no_assertion",
            Self::AssertionNotObserving => "assertion_not_observing",
            Self::AssertionNotCredited => "assertion_not_credited",
            Self::AssertionInert => "assertion_inert",
            Self::AssertionAdmissionUnproven => "assertion_admission_unproven",
            Self::WeakAssertion => "weak_assertion",
            Self::MissingInput => "missing_input",
            Self::MissingExactAssertion => "missing_exact_assertion",
            Self::ObservationUnconfirmed => "observation_unconfirmed",
        }
    }

    /// Whether this miss means ripr declined to credit an assertion (#5446).
    pub fn is_assertion_refusal_miss(self) -> bool {
        matches!(
            self,
            Self::AssertionNotCredited | Self::AssertionInert | Self::AssertionAdmissionUnproven
        )
    }
}

/// ripr's static verdict on one [`Probe`]: whether the related tests appear
/// to contain a discriminator that would notice the changed behavior, with
/// the evidence and gaps behind that verdict.
///
/// The class is static exposure evidence. It is not a runtime mutation
/// outcome and does not establish that the tests are sufficient.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Finding identifier. The classifiers set it to the probe id.
    pub id: String,
    /// Identity parts of the canonical gap this finding belongs to, when a
    /// producer assigned one. `None` means no canonical gap identity was
    /// assigned.
    pub canonical_gap: Option<FindingCanonicalGap>,
    /// The changed behavior this finding is about.
    pub probe: Probe,
    /// The exposure classification, such as `exposed` or
    /// `reachable_unrevealed`.
    pub class: ExposureClass,
    /// Per-stage evidence for reach, infect, propagate and reveal.
    pub ripr: RiprEvidence,
    /// Headline confidence in the classification, between 0 and 1. For Rust
    /// it is derived from the stage evidence and capped by the weakest stage;
    /// preview adapters use a per-class constant that is not on the same
    /// scale (see `confidence_basis`).
    pub confidence: f32,
    /// Why `confidence` is held at its value, for preview-adapter findings
    /// (#10700). Empty for Rust, whose score is not a per-class constant.
    /// Explains the number only; no decision helper reads it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confidence_basis: Vec<crate::domain::ConfidenceCap>,
    /// Human-readable lines naming the evidence the analysis found.
    pub evidence: Vec<String>,
    /// Human-readable lines naming evidence the analysis looked for and did
    /// not find.
    pub missing: Vec<String>,
    /// Where the changed value appears to flow, such as a return value.
    pub flow_sinks: Vec<FlowSinkFact>,
    /// Values related tests were seen to use, and discriminating values no
    /// related test was seen to use.
    pub activation: ActivationEvidence,
    /// Why the static analysis stopped short of a firmer verdict. Empty when
    /// nothing stopped it.
    pub stop_reasons: Vec<StopReason>,
    /// Number of matched related-test/oracle rows after the existing dedup,
    /// before bounded unique-first packing. Metadata only: the retained
    /// related_tests vector remains the semantic/selection input.
    /// Older producers and artifacts omit this field and retain their known
    /// vector count; absence cannot establish how many rows were discarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_tests_matched_total: Option<usize>,
    /// Tests ripr related to this change, with the oracle each one uses.
    /// Bounded: see `related_tests_matched_total` for the count before
    /// packing.
    pub related_tests: Vec<RelatedTest>,
    /// One suggested next action for a person or agent, when the producer
    /// named one.
    pub recommended_next_step: Option<String>,
    /// Source language the adapter that produced this finding identifies as.
    /// Additive optional per RIPR-SPEC-0026; populated by the per-language
    /// adapter (e.g. `RustAdapter` sets `Some(LanguageId::Rust)`).
    pub language: Option<crate::domain::LanguageId>,
    /// Adapter status for the source language. Omitted for `Rust` per the
    /// spec; preview adapters (TypeScript, Python) will set
    /// `Some(LanguageStatus::Preview)` when they land.
    pub language_status: Option<crate::domain::LanguageStatus>,
    /// Syntactic owner kind identified by preview language adapters.
    /// Additive optional per RIPR-SPEC-0026; omitted when the adapter does
    /// not yet have a bounded owner kind for the changed line.
    pub owner_kind: Option<crate::domain::OwnerKind>,
    /// Structured static limitation kind for preview evidence when the
    /// adapter can name one. Omitted when no static limit is known.
    pub static_limit_kind: Option<crate::domain::StaticLimitKind>,
    /// Significant tokens of the changed line — the *changed sink* the change
    /// touches. Additive optional per RIPR-SPEC-0028; populated by the Python
    /// preview adapter so a consumer can see what an oracle would need to
    /// observe. Omitted by adapters that do not compute it.
    pub changed_sink: Option<String>,
    /// Assertion text of the strongest related-test oracle the adapter
    /// inspected when deciding sink alignment. Additive optional per
    /// RIPR-SPEC-0028; omitted when no strong oracle was observed.
    pub observed_sink: Option<String>,
    /// Which token category the strongest oracle matched, surfacing *why* a
    /// strong oracle did or did not credit `exposed`. One of
    /// [`ORACLE_ALIGNMENT_VALUES`]. Additive optional per RIPR-SPEC-0028;
    /// omitted by adapters that do not compute sink alignment.
    pub oracle_alignment: Option<String>,
    /// Stable snake_case reason token explaining the `oracle_alignment` value.
    /// Additive optional per RIPR-SPEC-0028.
    pub alignment_reason: Option<String>,
    /// When family selection replaces `alignment_reason`, the strength-only
    /// sink-alignment reason before the override (#6910).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_alignment_reason: Option<String>,
    /// Producer-owned resolution of this finding's source against the
    /// candidate (head-side) revision (#3212 / #3280). Set by the producer
    /// that observed the diff evidence; `UnresolvedSubject` is the explicit
    /// unknown for surfaces that do not resolve it and the
    /// backward-compatibility default for artifacts written before the
    /// field existed. A `BaseDeleted` finding is base-side evidence; a
    /// `MovedOrRenamed` finding carries unresolved movement evidence.
    /// Neither is a candidate edit target.
    #[serde(default)]
    pub source_currentness: SourceCurrentness,
    /// Old-file (base revision) line number of the source this finding is
    /// about, for a finding on code the diff removed (#15335). The producer
    /// sets it from the diff's removed line when it can name exactly one;
    /// `None` for a candidate-side finding, and for a removed line whose old
    /// position the producer could not single out. `probe.location` stays the
    /// current-file position for every finding, because editor and SARIF
    /// consumers need a line that exists in the candidate.
    /// Omitted from serialized `Finding` when `None`; a missing field in an
    /// older artifact deserializes as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_line: Option<usize>,
    /// Old path of the file `base_line` counts in, when the diff itself says
    /// the file was renamed (#18014). The path is spelled as the diff spells
    /// it. Set only together with `base_line`: `None` for a file that kept its
    /// path, and for a diff that states no rename, where the old path is not
    /// guessed. `probe.location.file` stays the current path.
    /// Omitted from serialized `Finding` when `None`; a missing field in an
    /// older artifact deserializes as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_file: Option<PathBuf>,
    /// Typed analysis scope of the run that produced this finding (#5531).
    /// Required in every construction (no `Default` is applied by struct
    /// literals), so a producer must state its scope; repo-mode producers
    /// set it through [`Finding::mark_repo_scoped`]. Consumers read it via
    /// `Finding::analysis_mode`, never from the free-text evidence line.
    /// Omitted from serialized `Finding` when `diff`; a missing field in an
    /// older artifact deserializes as `diff`, which `analysis_mode` still
    /// refuses if the legacy evidence line says otherwise.
    #[serde(default, skip_serializing_if = "AnalysisScope::is_diff")]
    pub analysis_scope: AnalysisScope,
}

/// Analysis scope a [`Finding`] was produced under (#5531). Repo-mode
/// capability cells are looked up from this, never defaulted from a neighbor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisScope {
    /// Produced from a diff (the only scope Rust and the diff adapters use).
    #[default]
    Diff,
    /// Produced by a repo-mode run (#9896 TypeScript/JavaScript, #9923 Python).
    Repo,
}

impl AnalysisScope {
    fn is_diff(&self) -> bool {
        matches!(self, Self::Diff)
    }
}

/// Typed source-currentness disposition for a [`Finding`] (#3212 / #3280).
///
/// The vocabulary is deliberately conservative: the producer states which
/// revision owns the actionable source, or states that it could not tell.
/// It never claims a deleted-side record is current.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceCurrentness {
    /// The finding's source expression is present in the candidate source
    /// at the recorded location; the location is a candidate edit target.
    CandidateCurrent,
    /// The expression was removed on the candidate side. The retained
    /// evidence is base-side and is not a candidate edit target. In the C1
    /// producer slice, the recorded probe coordinate remains the projected
    /// new-side coordinate; consumer re-coordination is owned by #3281.
    BaseDeleted,
    /// Movement evidence exists (the same expression re-appears elsewhere
    /// in the candidate file), but the producer cannot prove the candidate
    /// identity of the exact source. Not a candidate edit target.
    MovedOrRenamed,
    /// The producing surface does not resolve source currentness; the
    /// disposition is explicitly unknown, never fabricated. Also the
    /// deserialize default for pre-#3280 artifacts.
    #[default]
    UnresolvedSubject,
}

impl SourceCurrentness {
    /// Stable wire label (matches the serde form).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CandidateCurrent => "candidate_current",
            Self::BaseDeleted => "base_deleted",
            Self::MovedOrRenamed => "moved_or_renamed",
            Self::UnresolvedSubject => "unresolved_subject",
        }
    }

    /// Delta-only resolution for producers that seed probes from head-side
    /// lines and never produce removed-only probes (#3281). A probe whose
    /// expression is candidate-side code (`after` present) is
    /// `CandidateCurrent`; a producer with no delta evidence at all stays
    /// the explicit unknown. Removed-only
    /// probes need the diff-level resolver in
    /// `analysis::probes` (movement evidence), not this helper.
    pub fn from_probe_delta(before: Option<&str>, after: Option<&str>) -> Self {
        match (before, after) {
            (_, Some(_)) => Self::CandidateCurrent,
            (None, None) => Self::UnresolvedSubject,
            // A before-only probe from a delta-only producer carries no
            // movement evidence; the diff-level resolver owns that case.
            (Some(_), None) => Self::UnresolvedSubject,
        }
    }

    /// Whether this disposition may drive current candidate-side
    /// obligations (repair routes, gate candidates, diagnostics, agent
    /// actions). Only established candidate currentness qualifies: base-side
    /// evidence and the explicit unknown are never silently upgraded
    /// because classification or severity suggests action (#3281).
    pub fn permits_candidate_action(&self) -> bool {
        matches!(self, Self::CandidateCurrent)
    }

    /// Whether the producer established that the source is base-side: the
    /// expression was deleted or moved on the candidate side. Narrower than
    /// `!permits_candidate_action()`, which also covers the explicit unknown
    /// of legacy and packet-driven findings.
    pub fn is_base_side(&self) -> bool {
        matches!(self, Self::BaseDeleted | Self::MovedOrRenamed)
    }
}

/// Controlled enum values for [`Finding::source_currentness`]. Registered in
/// `policy/output_contracts.txt` and documented in `docs/OUTPUT_SCHEMA.md`.
pub const SOURCE_CURRENTNESS_VALUES: [&str; 4] = [
    "candidate_current",
    "base_deleted",
    "moved_or_renamed",
    "unresolved_subject",
];

/// This producer reason requires a fresh physical source observation and cannot
/// be safely reused from a check artifact's diff/config-only identity.
pub const LIVE_PYTHON_TRUTHINESS_ALIGNMENT: &str = "strong_oracle_observes_dunder_truthiness";

/// Controlled enum values for [`Finding::oracle_alignment`]. Registered in
/// `policy/output_contracts.txt` and documented in `docs/OUTPUT_SCHEMA.md`.
pub const ORACLE_ALIGNMENT_VALUES: [&str; 5] = [
    "direct",
    "alias",
    "changed_sink_token",
    "orthogonal",
    "unknown",
];

/// The one gate for "a related test already reaches the boundary input and
/// only its oracle is weak" (#10622), shared by the Next-step producer and the
/// check advisory. It holds only when the finding's own evidence is a genuinely
/// weak credited oracle on the boundary test: infection detected the boundary
/// input, the discriminator stage is weak because the strongest oracle found is
/// weak (not a pairing, refusal or unverified-observation limitation), no
/// related row credits a strong or medium oracle (an exact assertion that is
/// not paired with the boundary call is a different gap), and no stop reason
/// says the call may not run. `unsafe_obligation` carried onto a classified
/// finding (#16302) is a note about the unsafe contract, not a reach limit, so
/// it does not withdraw the flag.
pub fn boundary_input_observed_with_weak_oracle(
    class: &ExposureClass,
    family: &ProbeFamily,
    infect: &crate::domain::StageEvidence,
    discriminate: &crate::domain::StageEvidence,
    related_tests: &[RelatedTest],
    stop_reasons: &[StopReason],
) -> bool {
    *class == ExposureClass::WeaklyExposed
        && *family == ProbeFamily::Predicate
        && infect.state == crate::domain::StageState::Yes
        && infect.summary == crate::domain::BOUNDARY_INPUT_OBSERVED_SUMMARY
        && discriminate.state == crate::domain::StageState::Weak
        && discriminate.summary.starts_with("Only ")
        && discriminate.summary.contains(" oracle found")
        && stop_reasons
            .iter()
            .all(|reason| *reason == StopReason::UnsafeObligation)
        && related_tests
            .iter()
            .any(|test| test.oracle_strength == crate::domain::OracleStrength::Weak)
        && !related_tests.iter().any(|test| {
            matches!(
                test.oracle_strength,
                crate::domain::OracleStrength::Strong | crate::domain::OracleStrength::Medium
            )
        })
}

impl Finding {
    /// The (file, line, expression) a finding speaks about. Probes of
    /// different families can sit on one expression (#11554); they share this
    /// key, so counts and selection can treat them as one verdict.
    pub fn expression_key(&self) -> (&std::path::Path, usize, &str) {
        (
            self.probe.location.file.as_path(),
            self.probe.location.line,
            self.probe.expression.as_str(),
        )
    }

    /// A weak predicate finding whose related tests already supply the changed
    /// boundary input (infection `yes`): the remaining gap is the oracle, not
    /// the input (#10622). Static evidence only. The finding must also carry
    /// the boundary-observed Next step itself, so the advisory never claims
    /// more than the Next step says: an assertion-shaped owner (which gets the
    /// assertion-helper Next step) or an earlier Next-step branch never
    /// qualifies.
    pub fn boundary_input_observed_with_weak_oracle(&self) -> bool {
        boundary_input_observed_with_weak_oracle(
            &self.class,
            &self.probe.family,
            &self.ripr.infect,
            &self.ripr.reveal.discriminate,
            &self.related_tests,
            &self.stop_reasons,
        ) && self.recommended_next_step.as_deref()
            == Some(crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP)
    }

    /// Related tests that supplied an oracle row or a refusal, skipping tests
    /// listed only as examined misses (see [`RelatedTest::is_examined_only`]).
    /// Gates that predate #5344 asked whether this set was empty.
    pub fn oracle_related_tests(&self) -> impl Iterator<Item = &RelatedTest> {
        self.related_tests
            .iter()
            .filter(|test| test.is_contributing())
    }

    /// The first contributing related test that calls the owner directly and
    /// pins it with a strong oracle: positive evidence that an exact
    /// assertion on the owner already exists (#15320). It says nothing about
    /// which input the assertion supplies or which branch that input takes.
    pub fn exact_owner_pin(&self) -> Option<&RelatedTest> {
        self.oracle_related_tests().find(|test| {
            test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
                && test.oracle_strength == crate::domain::OracleStrength::Strong
                && test.oracle.is_some()
        })
    }

    /// Public count projection without changing retained evidence or selection.
    pub fn related_tests_total(&self) -> usize {
        self.related_tests_matched_total
            .unwrap_or(self.related_tests.len())
            .max(self.related_tests.len())
    }

    /// Whether this finding meets the stop-reason rule: true when its class
    /// needs no stop reason (only the `*_unknown` classes do), or when at
    /// least one stop reason is recorded.
    pub fn unknown_has_stop_reason(&self) -> bool {
        !self.class.requires_stop_reason() || !self.stop_reasons.is_empty()
    }

    /// The stop reasons to report: the recorded ones, or the generic reason
    /// from [`StopReason::for_unknown_class`] when an unknown-class finding
    /// has none recorded.
    pub fn effective_stop_reasons(&self) -> Vec<StopReason> {
        if self.unknown_has_stop_reason() {
            return self.stop_reasons.clone();
        }
        StopReason::for_unknown_class(&self.class)
            .into_iter()
            .collect()
    }

    /// The single candidate-actionable eligibility authority (#3281, C2 of
    /// #3212): every count, gate candidate, repair route, diagnostic, and
    /// agent action derived from a finding must flow through this
    /// predicate. A finding qualifies only when its producer proved the
    /// source is candidate-current; `base_deleted` and `moved_or_renamed`
    /// are base-side evidence, and `unresolved_subject` (a Perl change the
    /// diff does not add a line to or whose source is not on disk, and
    /// pre-#3280 artifacts) is not established
    /// current. Classifications, severity, and repair readiness never
    /// upgrade a non-current finding.
    pub fn is_candidate_actionable(&self) -> bool {
        self.source_currentness.permits_candidate_action()
    }

    /// Whether the producer established that nothing in the workspace calls
    /// the changed owner (#14820): a candidate-current `no_static_path`
    /// finding with no static limit, reach ruled out, and the RIPR-SPEC-0219
    /// [`UNREFERENCED_IN_WORKSPACE`] marker, which the producer sets only
    /// when the owner's name occurs nowhere outside its own definition in a
    /// fully indexed workspace and the owner is not an entry point. That is
    /// a test-side gap (write a test that calls it), not an analysis limit.
    /// Any other `no_static_path` finding, including an owner some non-test
    /// code calls on a path ripr cannot trace, stays fail-closed.
    pub fn is_unreferenced_no_static_path(&self) -> bool {
        self.is_candidate_actionable()
            && self.class == ExposureClass::NoStaticPath
            && self.static_limit_kind.is_none()
            && self.ripr.reach.state == crate::domain::StageState::No
            && self.ripr.reach.summary.ends_with(UNREFERENCED_IN_WORKSPACE)
    }

    /// Whether the only thing between this finding and a test path is a proof
    /// harness ripr does not evaluate (#12921, RIPR-SPEC-0367). The single
    /// authority every count and surface reads: it separates "no guard found"
    /// from "a verifier harness exists but is unevaluated". It is a
    /// disclosure only: the class stays `no_static_path`, the harness earns no
    /// test credit, and nothing here claims the change is guarded.
    pub fn is_proof_harness_only(&self) -> bool {
        self.class == ExposureClass::NoStaticPath
            && self.static_limit_kind == Some(super::StaticLimitKind::ProofHarnessNotEvaluated)
    }

    /// The words every prose surface uses for the old position of removed code:
    /// `old line N`, followed by the old path when the diff renamed the file
    /// (#18014). `None` when the producer named no old line.
    pub fn old_line_text(&self) -> Option<String> {
        let line = self.base_line?;
        Some(match self.old_file_text() {
            Some(name) => format!("old line {line} of {name}"),
            None => format!("old line {line}"),
        })
    }

    /// The old path of removed code in a renamed file, quoted as code (#18014).
    pub fn old_file_text(&self) -> Option<String> {
        let file = self.base_file.as_ref()?;
        // Quoted as code, so Markdown cannot read `__init__` as emphasis; a
        // control character or backtick in a name cannot end the line or span.
        let mut name = String::new();
        for character in file.to_string_lossy().chars() {
            match character {
                '`' => name.push('\''),
                '\\' if cfg!(windows) => name.push('/'),
                other if other.is_control() => name.extend(other.escape_default()),
                other => name.push(other),
            }
        }
        Some(format!("`{name}`"))
    }

    /// The one sentence every surface uses to say a finding is not a
    /// candidate edit target (#11905). `None` for a candidate-current finding.
    /// Human, hover and any later renderer take the wording from here so a
    /// base-side finding reads the same on every surface. When the producer
    /// named the old-file line (`base_line`, #15335) the sentence ends with
    /// it, because the location beside it is a current-file position that
    /// every line of one removed run shares.
    pub fn source_currentness_disclosure(&self) -> Option<String> {
        if self.is_candidate_actionable() {
            return None;
        }
        // `unresolved_subject` means the producer could not tell, so it must
        // not be called base-side evidence.
        let reason = if self.source_currentness.is_base_side() {
            "base-side evidence, not a candidate edit target"
        } else {
            "source currentness not established, not a candidate edit target"
        };
        let old_line = self
            .old_line_text()
            .map(|text| format!(" ({text})"))
            .unwrap_or_default();
        Some(format!(
            "{} \u{2014} {reason}{old_line}",
            self.source_currentness.as_str()
        ))
    }

    /// Mark this finding as produced by a repo-mode run (#5531). The single
    /// place that sets the typed scope and derives the compatibility
    /// evidence line `analysis_scope: repo` (disclosed in
    /// `docs/LANGUAGE_ADAPTER_PREVIEW.md`) from it; idempotent.
    pub fn mark_repo_scoped(&mut self) {
        use crate::domain::language_capability::REPO_SCOPE_EVIDENCE_LINE;
        self.analysis_scope = AnalysisScope::Repo;
        if !self
            .evidence
            .iter()
            .any(|line| line == REPO_SCOPE_EVIDENCE_LINE)
        {
            self.evidence.push(REPO_SCOPE_EVIDENCE_LINE.to_string());
        }
    }

    /// Capability-table mode for this finding, fail closed (#5531): `None`
    /// when the typed scope says `diff` but the legacy evidence line says
    /// repo (a hand-stamped or pre-typed artifact finding), because the
    /// scope is then contradictory and no capability cell may be borrowed.
    pub fn analysis_mode(&self) -> Option<crate::domain::language_capability::AnalysisMode> {
        use crate::domain::language_capability::{AnalysisMode, finding_is_repo_scoped};
        match self.analysis_scope {
            AnalysisScope::Repo => Some(AnalysisMode::Repo),
            AnalysisScope::Diff if finding_is_repo_scoped(&self.evidence) => None,
            AnalysisScope::Diff => Some(AnalysisMode::Diff),
        }
    }
}

#[cfg(kani)]
#[path = "probe_kani.rs"]
mod kani_proofs;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod source_currentness_tests;

#[cfg(test)]
mod candidate_actionable_predicate_tests;

#[cfg(test)]
mod decision_helper_tests;
