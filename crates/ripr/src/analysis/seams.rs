//! Crate-private seam model per `docs/specs/RIPR-SPEC-0005-repo-seam-inventory.md`.
//!
//! This module introduces the seam evidence data types — `RepoSeam`,
//! `SeamId`, `SeamKind`, `RequiredDiscriminator`, `ExpectedSink`,
//! `SeamGripClass` — but does not walk source, attach evidence,
//! classify, or render output. Those
//! responsibilities land in subsequent work items
//! (`analysis/repo-seam-inventory-v1`, `analysis/test-grip-evidence-v1`,
//! `analysis/repo-ripr-classification-v1`, `output/repo-exposure-report-v1`).
//!
//! All items are `pub(crate)`. `policy/public_api.txt` is intentionally
//! unchanged: the seam model is internal until a real consumer contract
//! exists.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Stable seam identifier.
///
/// Deterministic across runs and across input file walk reorderings — and
/// across line-ending spellings of the same logical file (#7203): the local
/// coordinate is the byte offset the seam has in the file's CRLF→LF
/// normalized text, so a `core.autocrlf=true` checkout and an LF checkout
/// of one commit produce one ID.
/// Format: 16 lowercase hex chars, the FNV-1a 64-bit hash of the canonical
/// fields (file, owner, kind, normalized byte offset).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct SeamId(String);

impl SeamId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Behavior seam category. The initial set is syntax-backed; per
/// RIPR-SPEC-0005 § Non-Goals, MIR/trait-resolution kinds may be added
/// later. `ValidationBranch` from the spec is intentionally absent
/// until `analysis/test-grip-evidence-v1` adds detection — the model
/// admits new variants additively.
///
/// Rust-only boundary (#1937/#3039): [`SeamKind`] classifies behavior
/// boundaries found in current Rust source by the Rust seam inventory;
/// preview-language adapters emit domain [`crate::domain::ProbeFamily`] values
/// instead. The vocabularies are not semantically dual —
/// [`crate::domain::ProbeFamily::CallDeletion`]
/// detects a call site *removed by the diff*, while
/// [`SeamKind::CallPresence`] marks a *present* call-site boundary that
/// needs a call-expectation oracle — so there is deliberately no canonical
/// crosswalk between them. Preview-language limitations are expressed
/// through [`crate::domain::StaticLimitKind`], never through lossy
/// [`SeamKind`] conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum SeamKind {
    PredicateBoundary,
    ErrorVariant,
    ReturnValue,
    FieldConstruction,
    SideEffect,
    MatchArm,
    CallPresence,
}

impl SeamKind {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            SeamKind::PredicateBoundary => "predicate_boundary",
            SeamKind::ErrorVariant => "error_variant",
            SeamKind::ReturnValue => "return_value",
            SeamKind::FieldConstruction => "field_construction",
            SeamKind::SideEffect => "side_effect",
            SeamKind::MatchArm => "match_arm",
            SeamKind::CallPresence => "call_presence",
        }
    }

    /// Read a kind back from the text a review card carries. The walker
    /// constructs `SeamKind` values directly from probe shape strings via
    /// `seam_inventory::seam_kind_from_probe_shape`.
    pub(crate) fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "predicate_boundary" => SeamKind::PredicateBoundary,
            "error_variant" => SeamKind::ErrorVariant,
            "return_value" => SeamKind::ReturnValue,
            "field_construction" => SeamKind::FieldConstruction,
            "side_effect" => SeamKind::SideEffect,
            "match_arm" => SeamKind::MatchArm,
            "call_presence" => SeamKind::CallPresence,
            _ => return None,
        })
    }

    /// What a test has to check to notice this kind of change, in plain
    /// words (#11111). Two repair candidates on the same changed line differ
    /// only by this, so a choice between them is shown with it.
    pub(crate) fn plain_test_need(&self) -> &'static str {
        match self {
            SeamKind::PredicateBoundary => {
                "a test must use an input right at the edge of this condition and check the result"
            }
            SeamKind::ErrorVariant => "a test must check exactly which error is returned",
            SeamKind::ReturnValue => "a test must check the exact value returned",
            SeamKind::FieldConstruction => "a test must check this field's exact value",
            SeamKind::SideEffect => "a test must check that this effect happens",
            SeamKind::MatchArm => "a test must check which match arm runs",
            SeamKind::CallPresence => "a test must notice if this call is removed",
        }
    }
}

/// What a test would need to observe to grip this seam.
///
/// The variant set tracks what the inventory walker can currently
/// emit. Spec variants (e.g. `BranchTaken` for validation branches)
/// will be added when `analysis/test-grip-evidence-v1` introduces
/// the corresponding detection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RequiredDiscriminator {
    BoundaryValue { description: String },
    ErrorVariant { variant: String },
    ReturnValue { description: String },
    FieldValue { field: String },
    Effect { sink: String },
    MatchArmTaken { arm: String },
    CallSite { target: String },
}

impl RequiredDiscriminator {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            RequiredDiscriminator::BoundaryValue { .. } => "boundary_value",
            RequiredDiscriminator::ErrorVariant { .. } => "error_variant",
            RequiredDiscriminator::ReturnValue { .. } => "return_value",
            RequiredDiscriminator::FieldValue { .. } => "field_value",
            RequiredDiscriminator::Effect { .. } => "effect",
            RequiredDiscriminator::MatchArmTaken { .. } => "match_arm_taken",
            RequiredDiscriminator::CallSite { .. } => "call_site",
        }
    }
}

/// Where a seam's effect would manifest — the sink class a test must
/// observe to discriminate the changed behavior. Subsequent inventory
/// and classification PRs populate this from existing flow-sink facts.
/// `Unknown` will be added back when a kind without a determinable
/// sink is detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum ExpectedSink {
    ReturnValue,
    OutputField,
    ErrorChannel,
    SideEffect,
}

impl ExpectedSink {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            ExpectedSink::ReturnValue => "return_value",
            ExpectedSink::OutputField => "output_field",
            ExpectedSink::ErrorChannel => "error_channel",
            ExpectedSink::SideEffect => "side_effect",
        }
    }
}

/// Classification of how strongly current tests grip a seam.
///
/// The full set is locked in RIPR-SPEC-0005. The headline-eligibility
/// table on `is_headline_eligible` mirrors the spec's
/// "Headline Count vs Visible-Only Mapping" section and is consumed
/// by the upcoming `output/repo-exposure-report-v1` work item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum SeamGripClass {
    StronglyGripped,
    WeaklyGripped,
    Ungripped,
    ReachableUnrevealed,
    ActivationUnknown,
    PropagationUnknown,
    ObservationUnknown,
    DiscriminationUnknown,
    Opaque,
    Intentional,
    Suppressed,
}

impl SeamGripClass {
    /// Every grip class, in spec declaration order. Used by future
    /// renderers to enumerate per-class metric buckets.
    pub(crate) const ALL: [SeamGripClass; 11] = [
        SeamGripClass::StronglyGripped,
        SeamGripClass::WeaklyGripped,
        SeamGripClass::Ungripped,
        SeamGripClass::ReachableUnrevealed,
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
        SeamGripClass::Opaque,
        SeamGripClass::Intentional,
        SeamGripClass::Suppressed,
    ];

    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            SeamGripClass::StronglyGripped => "strongly_gripped",
            SeamGripClass::WeaklyGripped => "weakly_gripped",
            SeamGripClass::Ungripped => "ungripped",
            SeamGripClass::ReachableUnrevealed => "reachable_unrevealed",
            SeamGripClass::ActivationUnknown => "activation_unknown",
            SeamGripClass::PropagationUnknown => "propagation_unknown",
            SeamGripClass::ObservationUnknown => "observation_unknown",
            SeamGripClass::DiscriminationUnknown => "discrimination_unknown",
            SeamGripClass::Opaque => "opaque",
            SeamGripClass::Intentional => "intentional",
            SeamGripClass::Suppressed => "suppressed",
        }
    }

    /// The plain word human output leads with, shared with
    /// `ExposureClass::plain_label`: a seam whose tests reach it but miss the
    /// discriminator reads `weak` in `pilot` exactly as the changed line reads
    /// `weak` in `ripr check`. The schema value (`as_str`) is unchanged.
    pub(crate) fn plain_label(&self) -> &'static str {
        match self {
            SeamGripClass::StronglyGripped => "exposed",
            SeamGripClass::WeaklyGripped => "weak",
            SeamGripClass::Ungripped => "no path",
            SeamGripClass::ReachableUnrevealed => "unrevealed",
            SeamGripClass::ActivationUnknown
            | SeamGripClass::PropagationUnknown
            | SeamGripClass::ObservationUnknown
            | SeamGripClass::DiscriminationUnknown
            | SeamGripClass::Opaque => "unknown",
            SeamGripClass::Intentional => "intentional",
            SeamGripClass::Suppressed => "suppressed",
        }
    }

    /// `plain word, schema value` for human lines, or the value alone when
    /// the two are the same (`intentional`, `suppressed`).
    pub(crate) fn human_label(&self) -> String {
        if self.plain_label() == self.as_str() {
            self.as_str().to_string()
        } else {
            format!("{}, {}", self.plain_label(), self.as_str())
        }
    }

    /// Parse a schema value back to its class, for renderers that read the
    /// value out of a JSON artifact.
    pub(crate) fn from_schema_value(value: &str) -> Option<SeamGripClass> {
        SeamGripClass::ALL
            .into_iter()
            .find(|class| class.as_str() == value)
    }

    /// Whether this class counts toward the headline badge per
    /// RIPR-SPEC-0005 § "Headline Count vs Visible-Only Mapping".
    /// `Opaque`'s headline treatment is decided by badge policy at
    /// render time; this method returns `false` so the model itself
    /// stays policy-free.
    pub(crate) fn is_headline_eligible(&self) -> bool {
        matches!(
            self,
            SeamGripClass::Ungripped
                | SeamGripClass::WeaklyGripped
                | SeamGripClass::ReachableUnrevealed
                | SeamGripClass::ActivationUnknown
                | SeamGripClass::PropagationUnknown
                | SeamGripClass::ObservationUnknown
                | SeamGripClass::DiscriminationUnknown
        )
    }

    /// Whether the classifier stopped on a stage it could not establish
    /// (`opaque`, or an `*_unknown` class), so the class names a static
    /// limitation rather than a gap. `classify_seam` owns this meaning: a
    /// gap class (`weakly_gripped`, `ungripped`, `reachable_unrevealed`) is
    /// one it reached a verdict for, though later stages may still be
    /// unknown (a `weakly_gripped` seam can carry unknown propagation or
    /// observation); this predicate filters on the class, not the stages
    /// (#5497).
    pub(crate) fn is_static_limitation(&self) -> bool {
        matches!(
            self,
            SeamGripClass::ActivationUnknown
                | SeamGripClass::PropagationUnknown
                | SeamGripClass::ObservationUnknown
                | SeamGripClass::DiscriminationUnknown
                | SeamGripClass::Opaque
        )
    }
}

/// A first-class behavior seam discovered in a production file.
///
/// The `id` is computed from the canonical fields by `RepoSeam::new`; do
/// not assemble seams via field literals at call sites, because that would
/// allow constructing a seam whose `id` does not match its fields.
/// Parser-owned source span of a seam's expression, 1-based line and column
/// with an end-exclusive end. Columns count Unicode scalar values from the
/// line start plus one, matching cargo-mutants span columns for calibration
/// joins (#5336). `None` on a seam means span geometry was unavailable
/// (legacy cache, a test fixture, or a shape kind whose parser range does
/// not cover its expression); consumers must fall back to line-only
/// behavior, never to zero coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SeamSpan {
    pub(crate) start_line: usize,
    pub(crate) start_column: usize,
    pub(crate) end_line: usize,
    pub(crate) end_column: usize,
}

impl SeamSpan {
    pub(crate) fn start_point(&self) -> (usize, usize) {
        (self.start_line, self.start_column)
    }

    pub(crate) fn end_point(&self) -> (usize, usize) {
        (self.end_line, self.end_column)
    }

    /// Whether this span strictly encloses another span: this span covers the
    /// other span, and the two spans are not identical (#7179).
    pub(crate) fn strictly_encloses(&self, other: &SeamSpan) -> bool {
        self != other
            && self.start_point() <= other.start_point()
            && other.end_point() <= self.end_point()
    }
}

/// Line-start byte offsets for `source`, so callers deriving many spans
/// from one file pay the scan once instead of once per shape.
pub(crate) fn build_line_starts(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut line_starts = vec![0usize];
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            line_starts.push(index + 1);
        }
    }
    line_starts
}

/// Derive 1-based line/column geometry for a parser byte range. Returns
/// `None` (fail closed: the seam keeps line-only behavior) when the range
/// is inverted, empty, outside `source`, or not on character boundaries.
/// Test-only single-shot form; production reuses one per-file index via
/// `byte_span_to_lines_with_starts`.
#[cfg(test)]
pub(crate) fn byte_span_to_lines(
    source: &str,
    start_line: usize,
    start_byte: usize,
    end_byte: usize,
) -> Option<SeamSpan> {
    byte_span_to_lines_with_starts(
        source,
        &build_line_starts(source),
        start_line,
        start_byte,
        end_byte,
    )
}

/// `byte_span_to_lines` against a caller-owned per-file line index.
pub(crate) fn byte_span_to_lines_with_starts(
    source: &str,
    line_starts: &[usize],
    start_line: usize,
    start_byte: usize,
    end_byte: usize,
) -> Option<SeamSpan> {
    if start_byte >= end_byte || end_byte > source.len() {
        return None;
    }
    let line_col = |offset: usize| -> Option<(usize, usize)> {
        let line_idx = line_starts.partition_point(|start| *start <= offset);
        if line_idx == 0 {
            return None;
        }
        let line_start = line_starts[line_idx - 1];
        let column = source.get(line_start..offset)?.chars().count() + 1;
        Some((line_idx, column))
    };
    let (actual_start_line, start_column) = line_col(start_byte)?;
    if actual_start_line != start_line {
        return None;
    }
    let (end_line, end_column) = line_col(end_byte)?;
    Some(SeamSpan {
        start_line,
        start_column,
        end_line,
        end_column,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RepoSeam {
    id: SeamId,
    kind: SeamKind,
    file: PathBuf,
    owner: String,
    byte_offset: usize,
    display_line: usize,
    expression: String,
    required_discriminator: RequiredDiscriminator,
    expected_sink: ExpectedSink,
    span: Option<SeamSpan>,
    /// Inclusive source coverage for match heads whose identity stays at the
    /// `match` / `=>` token. Separate from calibration expression geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_lines: Option<(usize, usize)>,
    /// How a test calls the owner (#5357). Presentation only: not part of
    /// the seam ID. A seam deserialized from a cache entry written before
    /// the field existed reads `Unknown`, which renders no call.
    #[serde(default)]
    owner_call: OwnerCallShape,
    /// For a field write in a method (`self.count += 1`) only: whether the
    /// owner borrows its receiver (#12061). A borrowed receiver's write is
    /// read back from the value the method was called on; a by-value
    /// receiver writes a moved copy, so it is read from the value the call
    /// returns. `None` for every other seam and for a cache entry written
    /// before the fact existed, which words the read neutrally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_borrows_receiver: Option<bool>,
    /// The owner function's opt-out (`#[mutants::skip]` on the owner or an
    /// enclosing scope, #14139, #15000), decided once at extraction through
    /// [`crate::analysis::owner_opt_out::FileOwnerOptOuts`]. Not part of
    /// the seam ID. The repo-scope formats withhold such seams from their
    /// counts and disclose the number; other consumers ignore it. Absent for
    /// every seam whose owner carries no opt-out, so cached and serialized
    /// seams without the attribute are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_opt_out: Option<crate::analysis::owner_opt_out::OwnerOptOutReason>,
    /// Set only by [`Self::read_at_boundary`]: this review read the boundary
    /// against its diff, not from the head source (#20561). Never serialized,
    /// so no cache or artifact holds a diff-dependent reading.
    #[serde(skip)]
    boundary_read_against_diff: bool,
}

/// How a test can call a seam's owner function, read from the parser's item
/// facts (#5357). Suggested assertions name the owner through this, so a
/// method is never presented as a free-function call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum OwnerCallShape {
    /// Not established: lexical fallback, a cache entry older than the fact,
    /// a trait default method, a function-local `fn`, or an impl whose self
    /// type is not a plain named path. Renders no call syntax.
    #[default]
    Unknown,
    /// A module-level `fn`: `name(args)`.
    Free,
    /// An impl method with a `self` receiver: `<receiver>.name(args)`.
    Method { self_type: String },
    /// An impl associated function without `self`: `Type::name(args)`.
    Associated { self_type: String },
}

impl OwnerCallShape {
    /// Derive the call shape from the owner's parser facts. Every path that
    /// is not positively established stays `Unknown`.
    pub(crate) fn from_function(function: &crate::analysis::facts::FunctionFact) -> Self {
        use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
        match (&function.item.container, &function.impl_context) {
            (FunctionContainer::Free, FunctionImplContext::Free) => Self::Free,
            (
                FunctionContainer::Inherent { .. } | FunctionContainer::TraitImpl { .. },
                FunctionImplContext::Impl { self_type },
            ) if !self_type.trim().is_empty() => {
                let self_type = self_type.clone();
                if function.item.has_self_param {
                    Self::Method { self_type }
                } else {
                    Self::Associated { self_type }
                }
            }
            _ => Self::Unknown,
        }
    }

    /// Render a call of `name` with `arguments` placed between the
    /// parentheses. `Unknown` renders a placeholder comment naming the owner
    /// instead of a call that may not compile; an `arguments` placeholder
    /// comment is folded into it.
    pub(crate) fn call(&self, name: &str, arguments: &str) -> String {
        match self {
            Self::Free => format!("{name}({arguments})"),
            Self::Method { self_type } => {
                format!("/* {self_type} value */.{name}({arguments})")
            }
            Self::Associated { self_type } => format!("{self_type}::{name}({arguments})"),
            Self::Unknown => {
                let inner = arguments
                    .trim()
                    .strip_prefix("/*")
                    .and_then(|rest| rest.strip_suffix("*/"))
                    .unwrap_or(arguments)
                    .trim();
                format!("/* call {name} (receiver or path not established) with {inner} */")
            }
        }
    }
}

/// #14683: the result of a head-only match-arm seam's arm (`Size::Medium =>`
/// gives `450`) read from `source`, the seam file's whole text, under the
/// same fail-closed same-line rule the flow model applies to a head-only
/// arm probe (#14420). Presentation only: it is not part of the seam ID or
/// the cached seam, and a source whose line no longer holds this head reads
/// nothing.
pub(crate) fn match_arm_seam_result(seam: &RepoSeam, source: &str) -> Option<String> {
    let head = seam.expression().trim();
    let head_only = seam.kind() == SeamKind::MatchArm
        && head.ends_with("=>")
        && crate::analysis::mask_comments_and_strings(head)
            .matches("=>")
            .count()
            == 1;
    if !head_only {
        return None;
    }
    crate::analysis::classify::same_line_arm_result_in(head, seam.display_line(), source, 1)
}

impl RepoSeam {
    /// Construct a synthetic or already-normalized seam: the ID hashes the
    /// byte offset exactly as given.
    ///
    /// A producer that measured `byte_offset` against a real file's raw text
    /// must use [`RepoSeam::new_in_source`] instead, so line-ending spelling
    /// cannot move the ID (#7203). This constructor stays for test fixtures
    /// and synthetic profiles whose offsets carry no file spelling.
    ///
    /// `expression` is the source-code text at the seam origin and is
    /// surfaced verbatim in human/JSON output. It is *not* part of the
    /// canonical ID hash, so reformatting whitespace within an expression
    /// does not change `SeamId`.
    // Eight fields are intrinsic to a seam's identity and presentation;
    // grouping them into nested structs would force every call site
    // through extra constructors without making the data simpler.
    #[expect(
        clippy::too_many_arguments,
        reason = "Eight fields are intrinsic to a seam's identity and presentation; grouping them into nested structs forces every call site through extra constructors without simplifying the data."
    )]
    pub(crate) fn new(
        file: impl AsRef<Path>,
        owner: impl Into<String>,
        kind: SeamKind,
        byte_offset: usize,
        display_line: usize,
        expression: impl Into<String>,
        required_discriminator: RequiredDiscriminator,
        expected_sink: ExpectedSink,
    ) -> Self {
        RepoSeam::from_canonical_parts(
            file,
            owner,
            kind,
            byte_offset,
            byte_offset,
            display_line,
            expression,
            required_discriminator,
            expected_sink,
        )
    }

    /// Construct a seam whose `byte_offset` was measured against the source
    /// `crlf_pairs` was built from, hashing the ID's local coordinate over
    /// the file's logical content with CRLF pairs normalized to LF (#7203).
    ///
    /// The stored [`RepoSeam::byte_offset`] stays the raw offset into the
    /// source: rendering, span geometry and stub placement index the actual
    /// file bytes. Only the ID reads the normalized coordinate — the offset
    /// the seam would have in the same text with CRLF pairs spelled LF — so
    /// a checkout's line-ending spelling (`core.autocrlf=true`) cannot split
    /// one logical seam into `new`+`removed` across snapshots
    /// (RIPR-SPEC-0005 § "Stable Seam ID Rules"). This is the
    /// local-coordinate counterpart of [`normalize_path`], and mirrors the
    /// input-identity normalization `normalize_workspace_file_bytes`
    /// applies since #3118: CRLF and LF spell the same line break, while a
    /// standalone CR is preserved so invalid text cannot collide with a
    /// valid LF input.
    ///
    /// `crlf_pairs` must be [`CrlfPairPositions::build`] over the same
    /// source the offsets were measured against — the per-file table is
    /// built once beside `build_line_starts` and reused for every seam,
    /// keeping construction O(log pairs) per seam instead of a per-seam
    /// prefix scan.
    #[expect(
        clippy::too_many_arguments,
        reason = "The source-backed twin of `new`; it carries the same eight intrinsic fields plus the offset table the source's line endings produce."
    )]
    pub(crate) fn new_in_source(
        file: impl AsRef<Path>,
        owner: impl Into<String>,
        kind: SeamKind,
        byte_offset: usize,
        display_line: usize,
        expression: impl Into<String>,
        required_discriminator: RequiredDiscriminator,
        expected_sink: ExpectedSink,
        crlf_pairs: &CrlfPairPositions,
    ) -> Self {
        let identity_offset = crlf_pairs.normalized_identity_offset(byte_offset);
        RepoSeam::from_canonical_parts(
            file,
            owner,
            kind,
            byte_offset,
            identity_offset,
            display_line,
            expression,
            required_discriminator,
            expected_sink,
        )
    }

    /// Shared constructor: `identity_offset` is the local coordinate the ID
    /// hashes; `byte_offset` is the raw coordinate stored for rendering.
    #[expect(
        clippy::too_many_arguments,
        reason = "Internal funnel for `new`/`new_in_source`; the fields are the seam's intrinsic identity and presentation set."
    )]
    fn from_canonical_parts(
        file: impl AsRef<Path>,
        owner: impl Into<String>,
        kind: SeamKind,
        byte_offset: usize,
        identity_offset: usize,
        display_line: usize,
        expression: impl Into<String>,
        required_discriminator: RequiredDiscriminator,
        expected_sink: ExpectedSink,
    ) -> Self {
        let file_normalized = normalize_path(file.as_ref());
        let owner = owner.into();
        let id = compute_seam_id(&file_normalized, &owner, kind, &identity_offset.to_string());
        RepoSeam {
            id,
            kind,
            file: PathBuf::from(file_normalized),
            owner,
            byte_offset,
            display_line,
            expression: expression.into(),
            required_discriminator,
            expected_sink,
            span: None,
            source_lines: None,
            boundary_read_against_diff: false,
            owner_call: OwnerCallShape::Unknown,
            owner_borrows_receiver: None,
            owner_opt_out: None,
        }
    }

    /// Attach parser-owned span geometry. The seam ID is computed from
    /// file/owner/kind/byte offset only, so spans never change identity.
    pub(crate) fn with_span(mut self, span: SeamSpan) -> Self {
        self.span = Some(span);
        self
    }

    /// This boundary seam read at `comparison` instead of the comparison the
    /// source spells (#20561): the expression the evidence stages read and
    /// the required boundary both become `comparison`. The ID does not hold
    /// either, so the identity is unchanged.
    pub(crate) fn read_at_boundary(&self, comparison: String) -> Self {
        let mut read = self.clone();
        if let RequiredDiscriminator::BoundaryValue { description } =
            &mut read.required_discriminator
        {
            description.clone_from(&comparison);
        }
        read.expression = comparison;
        read.boundary_read_against_diff = true;
        read
    }

    /// Whether a review read this boundary against its diff
    /// ([`Self::read_at_boundary`]). The required boundary's text does not
    /// say so: an ordinary seam may word it apart from its expression.
    pub(crate) fn boundary_read_against_diff(&self) -> bool {
        self.boundary_read_against_diff
    }

    /// This seam spelled as `source` spells it: after
    /// [`Self::read_at_boundary`], the seam a card shows keeps the changed
    /// line's own text while its required boundary stays the one read.
    pub(crate) fn spelled_as(mut self, source: &RepoSeam) -> Self {
        self.expression.clone_from(&source.expression);
        self
    }

    /// Carry source coverage without changing display, ID or calibration span.
    pub(crate) fn with_source_lines(mut self, lines: Option<(usize, usize)>) -> Self {
        self.source_lines = lines;
        self
    }

    pub(crate) fn source_lines(&self) -> Option<(usize, usize)> {
        self.source_lines
            .filter(|(start, end)| *start > 0 && start <= end)
    }

    /// Attach the owner's call shape read from the parser (#5357).
    pub(crate) fn with_owner_call(mut self, owner_call: OwnerCallShape) -> Self {
        self.owner_call = owner_call;
        self
    }

    /// Record whether a field write's owner borrows its receiver (#12061).
    pub(crate) fn with_owner_borrows_receiver(mut self, borrows: Option<bool>) -> Self {
        self.owner_borrows_receiver = borrows;
        self
    }

    pub(crate) fn owner_borrows_receiver(&self) -> Option<bool> {
        self.owner_borrows_receiver
    }

    /// Record the owner's opt-out decision (#14139).
    pub(crate) fn with_owner_opt_out(
        mut self,
        opt_out: Option<crate::analysis::owner_opt_out::OwnerOptOutReason>,
    ) -> Self {
        self.owner_opt_out = opt_out;
        self
    }

    /// The owner's opt-out, when its function carries `#[mutants::skip]`.
    pub(crate) fn owner_opt_out(
        &self,
    ) -> Option<crate::analysis::owner_opt_out::OwnerOptOutReason> {
        self.owner_opt_out
    }

    /// Re-key a seam that shares its origin with a shorter seam of the same
    /// file, owner and kind (#16996): a one-line `a > 0 && b < 3` condition
    /// starts at the same byte as its first comparison `a > 0`. The origin
    /// alone cannot tell them apart, so the shorter, most specific seam keeps
    /// the origin-only ID and every enclosing one hashes its origin plus its
    /// [`RepoSeam::origin_extent`]. Seams that share no origin never take this
    /// path, so their IDs are unchanged (RIPR-SPEC-0005 § "Stable Seam ID
    /// Rules"). `identity_offset` is the line-ending-normalized origin the
    /// constructor hashed (#7203).
    pub(crate) fn with_shared_origin_extent(mut self, identity_offset: usize) -> Self {
        let coordinate = format!("{identity_offset}+{}", self.origin_extent());
        self.id = compute_seam_id(
            &normalize_path(&self.file),
            &self.owner,
            self.kind,
            &coordinate,
        );
        self
    }

    /// How far a seam reaches from its origin, counted in non-whitespace
    /// characters of its expression so reformatting and line endings cannot
    /// move it. It orders seams that share an origin (shortest first) and
    /// keys the enclosing ones (#16996).
    pub(crate) fn origin_extent(&self) -> usize {
        self.expression
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .count()
    }

    pub(crate) fn id(&self) -> &SeamId {
        &self.id
    }
    pub(crate) fn kind(&self) -> SeamKind {
        self.kind
    }
    pub(crate) fn file(&self) -> &Path {
        &self.file
    }
    pub(crate) fn owner(&self) -> &str {
        &self.owner
    }
    pub(crate) fn byte_offset(&self) -> usize {
        self.byte_offset
    }
    pub(crate) fn display_line(&self) -> usize {
        self.display_line
    }
    pub(crate) fn span(&self) -> Option<SeamSpan> {
        self.span
    }
    pub(crate) fn expression(&self) -> &str {
        &self.expression
    }
    pub(crate) fn required_discriminator(&self) -> &RequiredDiscriminator {
        &self.required_discriminator
    }
    pub(crate) fn expected_sink(&self) -> ExpectedSink {
        self.expected_sink
    }
    pub(crate) fn owner_call(&self) -> &OwnerCallShape {
        &self.owner_call
    }
    /// Whether this seam strictly encloses another seam: both seams carry
    /// parser spans and this seam's span strictly encloses the other's span (#7179).
    pub(crate) fn strictly_encloses(&self, other: &RepoSeam) -> bool {
        match (self.span(), other.span()) {
            (Some(outer_span), Some(inner_span)) => outer_span.strictly_encloses(&inner_span),
            _ => false,
        }
    }
}

/// Repo-root-relative path normalization: Unix separators, no leading `./`.
/// Used inside the ID hash so `src/x.rs`, `./src/x.rs`, and a Windows
/// checkout's `src\x.rs` produce the same seam ID across platforms. On Unix a
/// backslash is a file-name byte, not a separator: `src/a\b.rs` stays one
/// file, distinct from `src/a/b.rs`, and still opens under the root (#15908).
fn normalize_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    #[cfg(not(unix))]
    let s = s.replace('\\', "/");
    s.strip_prefix("./").unwrap_or(&s).to_string()
}

/// Byte positions of every CRLF pair in one source, ascending. Built once
/// per source file (beside [`build_line_starts`]) and reused for every seam
/// of that file, so identity normalization is one binary search per seam
/// instead of a per-seam prefix scan over large sources.
pub(crate) struct CrlfPairPositions {
    positions: Vec<usize>,
    source_len: usize,
}

impl CrlfPairPositions {
    pub(crate) fn build(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut positions = Vec::new();
        let mut index = 0;
        while index + 1 < bytes.len() {
            if bytes[index] == b'\r' && bytes[index + 1] == b'\n' {
                positions.push(index);
                index += 2;
            } else {
                index += 1;
            }
        }
        Self {
            positions,
            source_len: bytes.len(),
        }
    }

    /// The seam ID's local coordinate for a raw `byte_offset` measured
    /// against this source: the offset the same byte has after CRLF→LF
    /// normalization (#7203).
    ///
    /// Each pair before the offset shifts it by one byte; an offset that
    /// points at the LF of a pair lands where that pair collapses. A
    /// standalone CR is preserved, mirroring
    /// `normalize_workspace_file_bytes` (#3118): only a CRLF pair spells the
    /// same line break as LF, so text holding a lone CR cannot be read as
    /// the LF spelling of different content. An offset beyond the source's
    /// length clamps to the normalized length instead of underflowing.
    pub(crate) fn normalized_identity_offset(&self, byte_offset: usize) -> usize {
        let bound = byte_offset.min(self.source_len);
        let pairs_before = self.positions.partition_point(|position| *position < bound);
        bound - pairs_before
    }
}

/// FNV-1a 64-bit hash of the canonical seam fields, encoded as a 16-char
/// lowercase hex string.
///
/// FNV-1a is chosen because it is simple, has no third-party dependency,
/// and is stable across Rust versions — unlike
/// `std::collections::hash_map::DefaultHasher`, which is intentionally not
/// stable across releases. The hash never reads time, walk order, process
/// ID, or any other ambient state.
///
/// This uses the **same FNV-1a constants** as the Perl gap ID
/// (`crates/ripr/src/analysis/language/perl/mod.rs:3249`), the canonical
/// gap ID (`crates/ripr/src/analysis/canonical_gap.rs:128`), and the seam
/// cache (`crates/ripr/src/analysis/seam_cache.rs:1411`). Deliberate
/// parity: all gap/seam IDs across languages use one scheme. See #1722.
fn compute_seam_id(file: &str, owner: &str, kind: SeamKind, coordinate: &str) -> SeamId {
    // FNV-1a constants — deliberate parity with Perl adapter
    // (crates/ripr/src/analysis/language/perl/mod.rs). Both sides must use
    // identical constants so Rust and Perl gap IDs are comparable (#1722).
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    // Null byte separator avoids collisions: `\0` cannot appear in POSIX
    // or Windows file paths, in Rust module/identifier names that make up
    // owner symbols, in our static kind discriminants, or in the decimal
    // stringification of the coordinate. The coordinate is the decimal
    // origin, or `origin+extent` for a seam enclosing a shorter seam at the
    // same origin (#16996); `+` never appears in a plain decimal origin, so
    // the two forms cannot collide.
    let offset_str = coordinate;
    let parts: [&[u8]; 7] = [
        file.as_bytes(),
        b"\0",
        owner.as_bytes(),
        b"\0",
        kind.as_str().as_bytes(),
        b"\0",
        offset_str.as_bytes(),
    ];
    let mut hash: u64 = FNV_OFFSET;
    for part in parts {
        for byte in part {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    SeamId(format!("{hash:016x}"))
}

#[cfg(test)]
mod tests;
