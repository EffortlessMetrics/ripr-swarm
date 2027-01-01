//! Rust test stubs: from a static gap to a test the developer can run.
//!
//! A stub is a compiling `#[test]` placed where the owner can be called: the
//! owner file's governed inline `#[cfg(test)]` module, a new inline module at
//! the end of a top-level owner file that has none, or the producer-admitted
//! integration file. It calls the owner with its real receiver and argument
//! shape, fills a boundary input when the seam's own comparison names one,
//! builds the receiver from a constructor the impl establishes (`receiver`),
//! and leaves every value ripr cannot know as a labelled `todo!()`.
//!
//! The expected value is never invented. A value-seam stub always stops at
//! `todo!("ripr: …")` after exercising the call, so it fails until the
//! developer writes the value the behavior should produce. Static evidence
//! does not decide that value; the stub only makes writing it one step.
//!
//! This is suggestion text for a person or agent to apply. It is not a
//! repair-cage authorization; edit admission stays with `edit_cage`.

use super::ClassifiedSeam;
use super::new_test_target::{
    NewTestKind, NewTestTargetProposal, library_crate_name_for_root_file,
};
use super::repair_route::{
    RepairTargetSelection, cross_language_test_target_unresolved, repair_packet_eligibility,
};
use super::seams::{RepoSeam, RequiredDiscriminator, SeamKind};
use super::syntax::fn_signature::{
    OwnerContainer, OwnerParam, OwnerReceiver, OwnerSignature, field_init_is_returned,
    identifier_offsets, logical_chain_op, owner_signature_at, single_comparison, single_logical,
};
use super::syntax::{
    GovernedCfgTestModule, governed_cfg_test_modules, has_test_attribute,
    owner_gated_by_parent_mod_declarations, parse_clean_expression, parse_clean_source_file,
};
use super::test_grip_evidence::TestKind;
use ra_ap_syntax::ast::{self, HasName, HasVisibility};
use ra_ap_syntax::{AstNode, SyntaxKind};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Where the stub text goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TestStubPlacement {
    /// Insert `text` at `offset` (just before the closing brace) of the
    /// existing inline `#[cfg(test)] mod module_name` in `file`.
    ExistingInlineModule {
        file: PathBuf,
        module_name: String,
        offset: usize,
    },
    /// Insert `text` (a whole `#[cfg(test)] mod` item) at `offset`, the end
    /// of `file`.
    NewInlineModule { file: PathBuf, offset: usize },
    /// Create `file` with `text` as its whole content.
    NewIntegrationFile { file: PathBuf },
    /// Append `text` to the end of `file`, an existing integration test file
    /// the repair target already names. The file is read when the stub is
    /// computed so the test name is unique within it; the write re-reads and
    /// appends to its current bytes.
    ExistingIntegrationFile { file: PathBuf },
}

impl TestStubPlacement {
    pub(crate) fn file(&self) -> &Path {
        match self {
            Self::ExistingInlineModule { file, .. }
            | Self::NewInlineModule { file, .. }
            | Self::NewIntegrationFile { file }
            | Self::ExistingIntegrationFile { file } => file,
        }
    }

    pub(crate) fn kind_str(&self) -> &'static str {
        match self {
            Self::ExistingInlineModule { .. } => "existing_inline_module",
            Self::NewInlineModule { .. } => "new_inline_module",
            Self::NewIntegrationFile { .. } => "new_integration_file",
            Self::ExistingIntegrationFile { .. } => "existing_integration_file",
        }
    }

    pub(crate) fn offset(&self) -> Option<usize> {
        match self {
            Self::ExistingInlineModule { offset, .. } | Self::NewInlineModule { offset, .. } => {
                Some(*offset)
            }
            Self::NewIntegrationFile { .. } | Self::ExistingIntegrationFile { .. } => None,
        }
    }
}

/// The test-name uniqueness scope a stub is checked and written against: the
/// text it parses from (the whole owner file, or the whole existing
/// integration file) plus the byte range of the scope inside that text (the
/// chosen inline module's body, the whole file, or an empty range at the end
/// of the file for a new inline module). Carrying the parse unit and the
/// range together lets the presence and name-collision checks stay
/// parser-backed instead of searching raw text (#8990 review).
#[derive(Clone, Debug)]
struct StubScope<'a> {
    parse_unit: &'a str,
    range: Range<usize>,
}

impl StubScope<'_> {
    fn text(&self) -> &str {
        self.parse_unit.get(self.range.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RustTestStub {
    pub(crate) placement: TestStubPlacement,
    pub(crate) test_name: String,
    /// Exact text to insert at the placement offset, or the whole new file.
    pub(crate) text: String,
    /// The uniqueness scope already holds the identical test function: a
    /// second run for the same seam recomputed byte-identical text (#8891).
    /// The CLI reports "already written" instead of writing a duplicate.
    pub(crate) already_present: bool,
    /// Each `todo!()` the developer still fills, in source order.
    pub(crate) fill_ins: Vec<String>,
    /// Inputs ripr wrote from the seam's own comparison, as `name = value`.
    pub(crate) derived_inputs: Vec<String>,
    /// #8361: how the receiver was built when ripr could name a constructor
    /// (`subject = TokenBucket::new(5), as in the existing test ...`).
    pub(crate) receiver_setup: Option<String>,
    /// #8361: the inputs copied from an existing test's call
    /// (`amount = 10_000, as in the existing test ...`).
    pub(crate) input_setup: Option<String>,
    /// #21814: the old condition the caller named, when naming it changed the
    /// suggested inputs. `None` when the stub reads the same without it.
    pub(crate) replaced_condition: Option<String>,
}

/// Next step after a proposed return-value assertion cannot distinguish the operators.
pub(crate) const SAME_BOUNDARY_OUTPUT_GUIDANCE: &str = "Inspect the intended behavior. Add a test if you find an input or observable side effect that distinguishes the change.";

/// Typed reason no stub was produced. Every refusal names what blocked it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TestStubRefusal {
    NotAGap,
    SameBoundaryOutput,
    /// #21814: inputs where the old and changed conditions differ exist, but
    /// the owner returns the same value for each one ripr tried.
    SameOldOutput,
    /// #21814: the old and changed conditions agree for every input.
    SameCondition,
    CrossLanguage,
    NotRustSource,
    ObserverRequired,
    FieldNotReturned,
    FieldWrittenInMethod,
    FieldWrittenByValue,
    SourceUnparsed,
    OwnerUnsupported,
    OwnerAsync,
    OwnerUnsafe,
    OwnerGeneric,
    OwnerGenericImpl,
    ParameterUnsupported,
    FormatterParameter,
    /// #22540: the changed line is only text of the command-line help.
    HelpText,
    NoReturnValue,
    OpaqueReturn,
    OutOfLineTestModule,
    AmbiguousTestModule,
    OwnerInNestedModule,
    OwnerTraitMethod,
}

impl TestStubRefusal {
    /// The changed comparison itself is why no input helps.
    pub(crate) const INDISTINGUISHABLE: [Self; 3] = [
        Self::SameBoundaryOutput,
        Self::SameOldOutput,
        Self::SameCondition,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotAGap => "not_a_gap",
            Self::SameBoundaryOutput => "same_boundary_output",
            Self::SameOldOutput => "same_old_output",
            Self::SameCondition => "same_condition",
            Self::CrossLanguage => "cross_language_target",
            Self::NotRustSource => "not_rust_source",
            Self::ObserverRequired => "observer_required",
            Self::FieldNotReturned => "field_not_returned",
            Self::FieldWrittenInMethod => "field_written_in_method",
            Self::FieldWrittenByValue => "field_written_by_value",
            Self::SourceUnparsed => "source_unparsed",
            Self::OwnerUnsupported => "owner_unsupported",
            Self::OwnerAsync => "owner_async",
            Self::OwnerUnsafe => "owner_unsafe",
            Self::OwnerGeneric => "owner_generic",
            Self::OwnerGenericImpl => "owner_generic_impl",
            Self::ParameterUnsupported => "parameter_unsupported",
            Self::FormatterParameter => "formatter_parameter",
            Self::HelpText => "help_text",
            Self::NoReturnValue => "no_return_value",
            Self::OpaqueReturn => "opaque_return",
            Self::OutOfLineTestModule => "out_of_line_test_module",
            Self::AmbiguousTestModule => "ambiguous_test_module",
            Self::OwnerInNestedModule => "owner_in_nested_module",
            Self::OwnerTraitMethod => "owner_trait_method",
        }
    }

    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::NotAGap => "the seam is not a reported gap",
            Self::SameBoundaryOutput => {
                "the proposed boundary input returns the same value with both comparison operators, so asserting on that return value cannot distinguish them"
            }
            Self::SameOldOutput => {
                "the function returns the same value with the old and the new condition for every input ripr tried, so none of them tells the two apart"
            }
            Self::SameCondition => {
                "the condition selected here gives the same answer as the old one for every input, so no test of it can tell the two apart"
            }
            Self::CrossLanguage => "the test target is in another language",
            Self::NotRustSource => "the owner is not a Rust source file",
            Self::ObserverRequired => {
                "the change shows up as a side effect or call, which needs an observer or mock ripr cannot write"
            }
            Self::FieldNotReturned => {
                "the changed field is set on a struct literal the owner does not return directly (as its tail or `return` value), so the stub cannot tell which value to assert on"
            }
            Self::FieldWrittenInMethod => {
                "the change sets a field of `self` inside a method instead of building a value the method returns, so the stub cannot tell which value to assert on"
            }
            Self::FieldWrittenByValue => {
                "the change sets a field of a by-value `self` inside a method, which writes a moved copy the caller's binding never sees, so the stub cannot tell which value to assert on"
            }
            Self::SourceUnparsed => "the owner file did not parse cleanly",
            Self::OwnerUnsupported => {
                "the owner is a trait default method or nested function, sits in an impl local to a block or whose self type is not a plain path, sits behind a cfg a plain `cargo test` build may not enable, or takes a typed `self` receiver"
            }
            Self::OwnerAsync => "the owner is async and needs a runtime the stub cannot pick",
            Self::OwnerUnsafe => "the owner is unsafe; its preconditions need a person",
            Self::OwnerGeneric => "the owner has type parameters the stub cannot choose",
            Self::OwnerGenericImpl => {
                "the owner's impl has type or const generics (its own parameters or its self type's arguments) the stub cannot choose; lifetime-only generics are supported"
            }
            Self::ParameterUnsupported => {
                "a parameter or the return type uses `impl Trait`, an unnamed pattern, a module-relative path the test cannot reach, or an associated type the stub cannot name through this impl"
            }
            Self::FormatterParameter => {
                "a parameter is a `&mut fmt::Formatter`, which a test cannot build, and the text the owner writes leaves only through it; call the owner from a small type's `Display::fmt` in the test and assert on the formatted string"
            }
            Self::HelpText => {
                "the changed line holds only help text for a command-line argument, which shows up in the printed help and not in a value a test of this function would compare"
            }
            Self::NoReturnValue => "the owner returns no value to assert on",
            Self::OpaqueReturn => "the owner returns `impl Trait`, which cannot be compared",
            Self::OutOfLineTestModule => {
                "the owner's tests live in an out-of-line `mod tests;` file"
            }
            Self::AmbiguousTestModule => {
                "the owner file has no inline test module gated by plain `cfg(test)` to insert into"
            }
            Self::OwnerInNestedModule => {
                "the owner is in a nested module with no inline test module of its own"
            }
            Self::OwnerTraitMethod => {
                "the owner implements a trait method, and the trait in the impl header is not a plain path the test can name in `<Type as Trait>::method`"
            }
        }
    }
}

/// Stub for one classified seam given the current text of its file.
///
/// `was` is the condition the seam's comparison replaced, when the caller
/// knows it (#21814); see [`rust_test_stub_replacing`].
pub(crate) fn rust_test_stub_for_classified_seam(
    root: &Path,
    entry: &ClassifiedSeam,
    source: &str,
    was: Option<&str>,
) -> Result<RustTestStub, TestStubRefusal> {
    if !entry.class.is_headline_eligible() {
        return Err(TestStubRefusal::NotAGap);
    }
    rust_test_stub_for_selected_classified_seam(root, entry, source, was)
}

/// Placement for a successfully selected explicit scaffold, including a seam
/// already discriminated by tests. This does not establish a gap or admit a
/// repair transaction; those callers retain their separate eligibility checks.
pub(crate) fn rust_test_stub_for_selected_classified_seam(
    root: &Path,
    entry: &ClassifiedSeam,
    source: &str,
    was: Option<&str>,
) -> Result<RustTestStub, TestStubRefusal> {
    if cross_language_test_target_unresolved(entry) {
        return Err(TestStubRefusal::CrossLanguage);
    }
    // Only the producer's target selection is read here. A stub is suggestion
    // text, so it does not wait on the repair-packet flip; that stays with
    // the packet surfaces.
    let selection = repair_packet_eligibility(entry).readiness.target_selection;
    let target = match &selection {
        RepairTargetSelection::Proposed(proposal) if proposal.kind == NewTestKind::Integration => {
            Some(IntegrationTarget::New(proposal))
        }
        // The repair packet's edit cage allows only this existing integration
        // file, so the stub goes there rather than into the production file.
        RepairTargetSelection::Existing(existing)
            if matches!(
                existing.test_kind(),
                TestKind::Integration | TestKind::DeclaredIntegration
            ) =>
        {
            let file = existing.file().to_path_buf();
            let crate_name = library_crate_name_for_root_file(root, entry.seam.file(), Some(&file));
            let target_source = std::fs::read_to_string(root.join(&file)).ok();
            match (crate_name, target_source) {
                (Some(crate_name), Some(source)) => Some(IntegrationTarget::Existing {
                    file,
                    crate_name,
                    source,
                }),
                _ => None,
            }
        }
        _ => None,
    };
    rust_test_stub_for_target(&entry.seam, target, source, Some(root), was)
}

/// An integration test file a stub is routed to instead of the owner file.
pub(crate) enum IntegrationTarget<'a> {
    /// A producer-admitted new file.
    New(&'a NewTestTargetProposal),
    /// The existing integration test file the repair target names, for an
    /// owner in the library crate root of `crate_name`.
    Existing {
        file: PathBuf,
        crate_name: String,
        /// Current content of `file`, the test-name uniqueness scope.
        source: String,
    },
}

/// Stub for one seam. `integration` is a producer-admitted integration
/// proposal; when present the stub goes into that new file.
pub(crate) fn rust_test_stub(
    seam: &RepoSeam,
    integration: Option<&NewTestTargetProposal>,
    source: &str,
    package_root: Option<&Path>,
) -> Result<RustTestStub, TestStubRefusal> {
    rust_test_stub_replacing(seam, integration, source, package_root, None)
}

/// [`rust_test_stub`] for a comparison that replaced the condition `was`:
/// `false` for an added guard or `||` operand, `true` for an added `&&`
/// operand. The inputs are chosen where the two conditions differ (#21814).
pub(crate) fn rust_test_stub_replacing(
    seam: &RepoSeam,
    integration: Option<&NewTestTargetProposal>,
    source: &str,
    package_root: Option<&Path>,
    was: Option<&str>,
) -> Result<RustTestStub, TestStubRefusal> {
    rust_test_stub_for_target(
        seam,
        integration.map(IntegrationTarget::New),
        source,
        package_root,
        was,
    )
}

fn rust_test_stub_for_target(
    seam: &RepoSeam,
    integration: Option<IntegrationTarget<'_>>,
    source: &str,
    package_root: Option<&Path>,
    was: Option<&str>,
) -> Result<RustTestStub, TestStubRefusal> {
    if seam.file().extension().and_then(|ext| ext.to_str()) != Some("rs") {
        return Err(TestStubRefusal::NotRustSource);
    }
    match seam.kind() {
        // #11402: a changed push into a bare collection may still be
        // written as an exact contents check, decided once the signature
        // is read below; any other effect needs an observer or mock.
        SeamKind::SideEffect
            if crate::analysis::classify::direct_collection_mutation_receiver(
                seam.expression(),
            )
            .is_some() => {}
        SeamKind::SideEffect | SeamKind::CallPresence => {
            return Err(TestStubRefusal::ObserverRequired);
        }
        SeamKind::FieldConstruction
        | SeamKind::PredicateBoundary
        | SeamKind::ReturnValue
        | SeamKind::MatchArm
        | SeamKind::ErrorVariant => {}
    }
    let signature =
        owner_signature_at(source, seam.byte_offset()).ok_or(TestStubRefusal::SourceUnparsed)?;
    if seam.kind() == SeamKind::SideEffect
        && pushed_buffer_parameter(seam, &signature, source).is_none()
    {
        return Err(TestStubRefusal::ObserverRequired);
    }
    if package_root.is_some_and(|root| owner_gated_by_parent_mod_declarations(root, seam.file())) {
        return Err(TestStubRefusal::OwnerUnsupported);
    }
    check_signature(&signature)?;
    // #11398: a field write in a method (`self.timeout = t * 2`) builds no
    // returned literal; the value to assert on is the receiver after the
    // call, which the stub cannot write, so say that rather than the
    // struct-literal reason below.
    if seam.kind() == SeamKind::FieldConstruction
        && crate::analysis::classify::field_assignment_target(seam.expression()).is_some()
    {
        // #12061: only a borrowed receiver is written in place. A by-value
        // (or typed) receiver writes a moved copy, so the value to assert on
        // is what the call returns, not the binding it was called on.
        return Err(match signature.receiver {
            Some(OwnerReceiver::Ref | OwnerReceiver::RefMut) => {
                TestStubRefusal::FieldWrittenInMethod
            }
            _ => TestStubRefusal::FieldWrittenByValue,
        });
    }
    // A changed field is visible to the stub's assertion only when the
    // struct literal holding it is the value the owner returns.
    if seam.kind() == SeamKind::FieldConstruction
        && field_init_is_returned(source, seam.byte_offset()) != Some(true)
    {
        return Err(TestStubRefusal::FieldNotReturned);
    }

    let integration_crate = match &integration {
        Some(IntegrationTarget::New(proposal)) => proposal
            .owner
            .split("::")
            .next()
            .filter(|name| !name.is_empty()),
        Some(IntegrationTarget::Existing { crate_name, .. }) => Some(crate_name.as_str()),
        None => None,
    };
    let (placement, indent, scope) = match (&integration, integration_crate) {
        (Some(IntegrationTarget::New(proposal)), Some(_))
            if matches!(signature.container, OwnerContainer::Free) =>
        {
            (
                TestStubPlacement::NewIntegrationFile {
                    file: proposal.file.clone(),
                },
                String::new(),
                // A new integration file is empty; the owner file is only the
                // parse unit the (empty) scope range points into.
                StubScope {
                    parse_unit: source,
                    range: source.len()..source.len(),
                },
            )
        }
        // A crate-root `pub fn` is the only free owner an integration test
        // can name through `use <crate>::*`; any other owner keeps the
        // inline placement.
        (
            Some(IntegrationTarget::Existing {
                file,
                source: target_source,
                ..
            }),
            Some(_),
        ) if matches!(signature.container, OwnerContainer::Free)
            && signature.parent_modules.is_empty()
            && owner_is_plain_pub(source, seam.byte_offset()) =>
        {
            (
                TestStubPlacement::ExistingIntegrationFile { file: file.clone() },
                String::new(),
                // The whole integration file is the uniqueness scope.
                StubScope {
                    parse_unit: target_source.as_str(),
                    range: 0..target_source.len(),
                },
            )
        }
        _ => inline_placement(seam.file(), source, &signature, seam.byte_offset())?,
    };
    let integration_placement = matches!(
        placement,
        TestStubPlacement::NewIntegrationFile { .. }
            | TestStubPlacement::ExistingIntegrationFile { .. }
    );
    let scope_import = if integration_placement {
        format!("use {}::*;", integration_crate.unwrap_or("crate"))
    } else {
        "use super::*;".to_string()
    };

    // #12711: the contents-check stub is not an observer test; it takes the
    // name ending the repair brief suggests for the same check.
    let contents_check = pushed_buffer_parameter(seam, &signature, source).is_some();
    let base_name = if contents_check {
        crate::analysis::repair_route::collection_contents_test_name(&signature.name)
    } else {
        format!(
            "{}_{}",
            snake_case(&signature.name),
            name_suffix(seam.kind())
        )
    };
    let path_scope = if integration_placement {
        PathScope::Integration(integration_crate.unwrap_or("crate"))
    } else {
        PathScope::ChildModule
    };
    let body_for = |inputs: SeamInputs<'_>| {
        stub_body(
            seam,
            &signature,
            &scope_import,
            source,
            path_scope,
            &scope,
            inputs,
        )
    };
    let compared = was.and_then(|was| {
        separating::compare(seam, &signature, source, was).map(|compared| (was, compared))
    });
    let boundary_literals = separating_boundary_literals(compared.as_ref(), seam, source);
    let mut replaced_condition = None;
    let mut body = match compared.as_ref() {
        // #17454: inputs copied from an existing test may be the ones under
        // which both operators return the same value (`threshold = 100` for a
        // boundary at `amount = 0`). That says nothing about other inputs, so
        // the stub is written without the copy and the parameter stays a
        // fill-in; only a result that holds without copied values refuses.
        None => {
            let boundary = |copies| {
                body_for(SeamInputs::Boundary {
                    replaces: false,
                    copies,
                    literals: &boundary_literals,
                })
            };
            match boundary(true) {
                Err(TestStubRefusal::SameBoundaryOutput) => boundary(false)?,
                other => other?,
            }
        }
        Some((_, separating::Comparison::Same)) => return Err(TestStubRefusal::SameCondition),
        Some((was, separating::Comparison::Differ(choices))) => {
            // A moved file-const limit names a verified literal input; use it
            // before generic separating choices such as `MAX + 1` (#22282).
            if !boundary_literals.is_empty() {
                replaced_condition = Some(was.to_string());
                body_for(SeamInputs::Boundary {
                    replaces: true,
                    copies: false,
                    literals: &boundary_literals,
                })?
            } else {
                // The first input whose result differs, or is not known. A choice
                // the stub cannot use for another reason ends the search there.
                let operator_only =
                    choices.iter().all(Option::is_none) && !matches!(was.trim(), "true" | "false");
                let mut chosen = Err(if operator_only {
                    TestStubRefusal::SameBoundaryOutput
                } else {
                    TestStubRefusal::SameOldOutput
                });
                // Two inputs are tried at a few values only, so none of them
                // passing the other operands proves nothing.
                let mut pair_decided = false;
                for choice in choices {
                    let chosen_inputs = match choice {
                        Some(separation) => separation.inputs.clone(),
                        None => Some(boundary_inputs(seam, &signature))
                            .filter(|inputs| !inputs.is_empty())
                            .unwrap_or_else(|| {
                                length_inputs::length_inputs(seam, &signature, source)
                            }),
                    };
                    let stated;
                    let inputs = match siblings(seam, &signature, source, &chosen_inputs) {
                        Siblings::Decide => {
                            pair_decided |= chosen_inputs.len() > 1;
                            continue;
                        }
                        Siblings::Unread => {
                            stated = separating::stated(seam, was);
                            SeamInputs::Separate(&stated)
                        }
                        Siblings::Leave => match choice {
                            Some(separation) => SeamInputs::Separate(separation),
                            None => SeamInputs::Boundary {
                                replaces: true,
                                copies: false,
                                literals: &boundary_literals,
                            },
                        },
                    };
                    let needs_was = matches!(inputs, SeamInputs::Separate(_));
                    match body_for(inputs) {
                        Err(TestStubRefusal::SameBoundaryOutput) => {}
                        outcome => {
                            replaced_condition = needs_was.then(|| was.to_string());
                            chosen = outcome;
                            break;
                        }
                    }
                }
                if chosen.is_err() && pair_decided {
                    let stated = separating::stated(seam, was);
                    chosen = body_for(SeamInputs::Separate(&stated));
                    replaced_condition = Some(was.to_string());
                }
                chosen?
            }
        }
    };
    if replaced_condition.is_none()
        && let Some((was, separating::Comparison::Differ(_))) = compared.as_ref()
    {
        replaced_condition = Some(was.to_string());
    }
    prefer_separating_derived_inputs(&mut body, compared.as_ref(), seam, source);
    // #8891: a second run for the same seam recomputes byte-identical text.
    // When the name collision is that earlier stub, the CLI reports "already
    // written" instead of suffixing a `_2` duplicate; a different test that
    // happens to share the name still suffixes as before.
    let unique_name = unique_test_name(&base_name, &scope);
    // #8990 review X1: ripr's own earlier write can sit under a suffixed name
    // (`_2`) when another test owns the base. Every candidate name up to the
    // first free one is searched for the identical rendering; the first
    // candidate whose on-disk `#[test]` fn is byte-identical reports
    // `already_present` under the matched name. A different body under a
    // candidate name does not match, so that case still suffixes.
    let mut matched: Option<(String, String)> = None;
    let mut candidate_number = 1usize;
    loop {
        let candidate = if candidate_number == 1 {
            base_name.clone()
        } else {
            format!("{base_name}_{candidate_number}")
        };
        if candidate == unique_name {
            break;
        }
        let rendered = render_test_fn(seam, &signature, &candidate, &body, &indent);
        if scope_contains_test_fn(&scope, seam, &rendered, &candidate) {
            matched = Some((candidate, rendered));
            break;
        }
        candidate_number += 1;
    }
    // #12711: a contents-check stub written before the rename sits under the
    // kind's own name; the identical test under that name is still ripr's
    // earlier write, not a reason to write a second copy.
    if matched.is_none() && contents_check {
        let earlier_base = format!(
            "{}_{}",
            snake_case(&signature.name),
            name_suffix(seam.kind())
        );
        // The earlier writer may have suffixed (`_2`, ...) when another test
        // owned the name, so search every candidate up to the first free one.
        let mut number = 1usize;
        loop {
            let earlier = if number == 1 {
                earlier_base.clone()
            } else {
                format!("{earlier_base}_{number}")
            };
            if !scope_contains_fn_named(&scope, &earlier) {
                break;
            }
            let rendered = render_test_fn(seam, &signature, &earlier, &body, &indent);
            if scope_contains_test_fn(&scope, seam, &rendered, &earlier) {
                matched = Some((earlier, rendered));
                break;
            }
            number += 1;
        }
    }
    let (test_name, test_fn, already_present) = match matched {
        Some((name, rendered)) => (name, rendered, true),
        None if unique_name == base_name => (
            base_name.clone(),
            render_test_fn(seam, &signature, &base_name, &body, &indent),
            false,
        ),
        None => (
            unique_name.clone(),
            render_test_fn(seam, &signature, &unique_name, &body, &indent),
            false,
        ),
    };

    let text = match &placement {
        TestStubPlacement::ExistingInlineModule { .. } => format!("\n{test_fn}"),
        TestStubPlacement::NewInlineModule { .. } => {
            let separator = if source.ends_with('\n') { "\n" } else { "\n\n" };
            format!("{separator}#[cfg(test)]\nmod ripr_tests {{\n{test_fn}}}\n")
        }
        // #16061: a 2015-edition integration test names the library only
        // after `extern crate`; the new file is its crate root.
        TestStubPlacement::NewIntegrationFile { file } => match integration_crate {
            Some(krate)
                if package_root.is_some_and(|root| placed_file_is_edition_2015(root, file)) =>
            {
                format!("extern crate {krate};\n\n{test_fn}")
            }
            _ => test_fn,
        },
        TestStubPlacement::ExistingIntegrationFile { .. } => format!("\n{test_fn}"),
    };
    Ok(RustTestStub {
        placement,
        test_name,
        text,
        already_present,
        fill_ins: body.fill_ins,
        derived_inputs: body.derived_inputs,
        receiver_setup: body.receiver_setup,
        input_setup: body.input_setup,
        replaced_condition,
    })
}

/// Whether the package that owns the new integration file `file` (relative
/// to `root`) is positively on edition 2015. The owner is the nearest
/// `Cargo.toml` with a `[package]` table at or above the file's directory,
/// not stopping above `root`, so a workspace member decides for itself. Its
/// edition is the written one, the `[workspace.package]` edition it inherits
/// (`edition.workspace = true`, from the nearest manifest above with a
/// `[workspace]` table), or Cargo's default 2015 when none is written. An
/// unreadable or unresolved edition is not 2015.
fn placed_file_is_edition_2015(root: &Path, file: &Path) -> bool {
    // The owning package is the nearest manifest with a `[package]` table at
    // or above the placed file, inside the analysis root; its effective
    // edition comes from the same resolver test-target registration uses
    // (#17235), so an explicit `package.workspace` pointer is honored.
    let Some(file_dir) = file.parent() else {
        return false;
    };
    let Some((manifest, package)) = file_dir.ancestors().find_map(|dir| {
        let manifest = dir.join("Cargo.toml");
        let parsed = crate::bounded_input::read_metadata_toml(root.join(&manifest))
            .ok()?
            .parse::<toml::Table>()
            .ok()?;
        let package = parsed.get("package")?.as_table()?.clone();
        Some((manifest, package))
    }) else {
        return false;
    };
    package_edition(root, &manifest, &package) == Some(2015)
}

/// Whether the package that compiles `file` (relative to `root`) is
/// positively on edition 2018 or later, whichever manifest above the file
/// owns it (#21740). Every manifest at or above the file that declares a
/// package must agree, because the nearest one need not be the one that
/// compiles the file: a nested manifest may belong to a directory the outer
/// crate mounts as a module. A legacy `[project]` table, a manifest that
/// cannot be read or parsed, no package at all, an edition that does not
/// resolve, or a target with an older `edition` of its own is `false`.
pub(crate) fn owning_package_is_2018_or_later(root: &Path, file: &Path) -> bool {
    let mut found_package = false;
    for dir in file.ancestors().skip(1) {
        let manifest = dir.join("Cargo.toml");
        if !root.join(&manifest).exists() {
            continue;
        }
        let Some(parsed) = crate::bounded_input::read_metadata_toml(root.join(&manifest))
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
        else {
            return false;
        };
        if parsed.contains_key("project") {
            return false;
        }
        let Some(package) = parsed.get("package").and_then(toml::Value::as_table) else {
            continue;
        };
        let targets_are_modern = ["lib", "bin", "test", "example", "bench"]
            .iter()
            .filter_map(|kind| parsed.get(*kind))
            .flat_map(|target| match target {
                toml::Value::Array(targets) => targets.iter().collect(),
                target => vec![target],
            })
            .filter_map(|target| target.get("edition"))
            .all(|edition| {
                edition
                    .as_str()
                    .and_then(|year| year.parse::<u32>().ok())
                    .is_some_and(|year| year >= 2018)
            });
        if !targets_are_modern
            || !package_edition(root, &manifest, package).is_some_and(|year| year >= 2018)
        {
            return false;
        }
        found_package = true;
    }
    found_package
}

/// Whether the uniqueness scope already holds an actual `#[test]` function
/// identical to `rendered` — same `name`, same rendered text, modulo line
/// endings and indentation. Parser-backed (#8990 review X2): a copy of the
/// stub inside a block comment or a raw string is not a test Cargo runs, so
/// comment and string text never counts; only parsed `#[test]` fn items in
/// the scope compare. `false` when the parse unit does not parse cleanly, so
/// an unparseable scope never claims a write it cannot verify.
fn scope_contains_test_fn(
    scope: &StubScope<'_>,
    seam: &RepoSeam,
    rendered: &str,
    name: &str,
) -> bool {
    let Some(parse) = parse_clean_source_file(scope.parse_unit) else {
        return false;
    };
    let expected = normalize_test_fn_text(rendered);
    // A previous ripr wrote an earlier prompt for this same test. Match
    // those complete renderings too so --write preserves an existing stub.
    let mut previous: Vec<String> = whole_chain_prompt(seam, &expected)
        .into_iter()
        .chain(beside::without_asks(&expected))
        .collect();
    if expected.contains(PREDICATE_CHANGE_HINT) {
        // Every prompt in the stub: one per mutable output.
        let endings: Vec<String> = std::iter::once(&expected)
            .chain(&previous)
            .flat_map(|text| {
                PREVIOUS_PREDICATE_CHANGE_HINTS
                    .iter()
                    .map(|hint| text.replace(PREDICATE_CHANGE_HINT, hint))
            })
            .collect();
        previous.extend(endings);
    }
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .any(|function| {
            if !has_test_attribute(&function) || function.name().is_none_or(|n| n.text() != name) {
                return false;
            }
            let range = function.syntax().text_range();
            let start = usize::from(range.start());
            let end = usize::from(range.end());
            // The whole fn item — attributes, signature, and body — sits inside
            // the uniqueness scope.
            if start < scope.range.start || end > scope.range.end {
                return false;
            }
            let actual = normalize_test_fn_text(&function.syntax().text().to_string());
            actual == expected || previous.contains(&actual)
        })
}

/// Comparison text for a rendered or parsed test fn: line endings, per-line
/// indentation, blank lines, and pure comment lines normalized away, so the
/// check depends neither on the file's CRLF/LF choice nor on whether the
/// parser attaches leading comments to the fn item. The executable text —
/// attributes, signature, and body — is what identifies ripr's stub.
fn normalize_test_fn_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the innermost `fn` at `offset` is declared with plain `pub` (not
/// `pub(crate)` or another restriction), so a `use <crate>::*` can see it.
fn owner_is_plain_pub(source: &str, offset: usize) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let Ok(offset) = ra_ap_syntax::TextSize::try_from(offset) else {
        return false;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains_inclusive(offset))
        .min_by_key(|function| function.syntax().text_range().len())
        .and_then(|function| function.visibility())
        .is_some_and(|visibility| visibility.syntax().text() == "pub")
}

fn check_signature(signature: &OwnerSignature) -> Result<(), TestStubRefusal> {
    if matches!(signature.container, OwnerContainer::GenericImpl(_)) {
        return Err(TestStubRefusal::OwnerGenericImpl);
    }
    if matches!(signature.container, OwnerContainer::Unsupported(_))
        || signature.receiver == Some(OwnerReceiver::Typed)
    {
        return Err(TestStubRefusal::OwnerUnsupported);
    }
    if matches!(
        signature.container,
        OwnerContainer::TraitImpl {
            trait_path: None,
            ..
        }
    ) {
        return Err(TestStubRefusal::OwnerTraitMethod);
    }
    if signature.is_async {
        return Err(TestStubRefusal::OwnerAsync);
    }
    if signature.is_unsafe {
        return Err(TestStubRefusal::OwnerUnsafe);
    }
    if signature.has_type_generics {
        return Err(TestStubRefusal::OwnerGeneric);
    }
    if signature.has_unnameable_parameter_projection
        || signature
            .params
            .iter()
            .any(|param| param.ty.trim().is_empty() || is_unsupported_impl(&param.ty))
    {
        return Err(TestStubRefusal::ParameterUnsupported);
    }
    Ok(())
}

/// Inline placement in the owner file: a governed inline test module that
/// is a child of the owner's module (see [`pick_test_module`] when there are
/// several), or a new module at the end of a top-level owner file that has
/// no test module at all.
fn inline_placement<'a>(
    file: &Path,
    source: &'a str,
    signature: &OwnerSignature,
    owner_offset: usize,
) -> Result<(TestStubPlacement, String, StubScope<'a>), TestStubRefusal> {
    let modules = governed_cfg_test_modules(source).ok_or(TestStubRefusal::SourceUnparsed)?;
    let siblings = modules
        .iter()
        .filter(|module| module.parent_modules == signature.parent_modules)
        .collect::<Vec<_>>();
    let inline = siblings
        .iter()
        .filter(|module| module.is_inline)
        .copied()
        .collect::<Vec<&GovernedCfgTestModule>>();
    if siblings.iter().any(|module| !module.is_inline) {
        return Err(TestStubRefusal::OutOfLineTestModule);
    }
    // A module gated by more than `cfg(test)` (a feature, a target) may not
    // be built by `cargo test`, so a stub there could never compile or run.
    if !inline.is_empty() && !inline.iter().any(|module| module.enabled_in_test_build) {
        return Err(TestStubRefusal::AmbiguousTestModule);
    }
    let plain = inline
        .iter()
        .copied()
        .filter(|module| module.enabled_in_test_build)
        .collect::<Vec<_>>();
    let chosen = match plain.as_slice() {
        [] => None,
        [module] => Some(*module),
        several => Some(
            pick_test_module(several, source, &signature.name, owner_offset)
                .ok_or(TestStubRefusal::AmbiguousTestModule)?,
        ),
    };
    match chosen {
        Some(module) => {
            let offset = module
                .close_brace_start
                .ok_or(TestStubRefusal::AmbiguousTestModule)?;
            let module_indent = line_indent(source, module.item_start);
            // The uniqueness scope is the module body; the parse unit is the
            // whole file, so presence and name checks see real fn items only.
            let scope = match module.body_start {
                Some(start) => StubScope {
                    parse_unit: source,
                    range: start..offset,
                },
                None => StubScope {
                    parse_unit: source,
                    range: 0..source.len(),
                },
            };
            Ok((
                TestStubPlacement::ExistingInlineModule {
                    file: file.to_path_buf(),
                    module_name: module.name.clone(),
                    offset,
                },
                format!("{module_indent}    "),
                scope,
            ))
        }
        None if signature.parent_modules.is_empty() => Ok((
            TestStubPlacement::NewInlineModule {
                file: file.to_path_buf(),
                offset: source.len(),
            },
            "    ".to_string(),
            StubScope {
                parse_unit: source,
                range: source.len()..source.len(),
            },
        )),
        None => Err(TestStubRefusal::OwnerInNestedModule),
    }
}

/// One of several inline test modules beside the owner, chosen without
/// guessing at intent: the modules whose body already names the owner
/// (as an identifier token, so comments and strings do not count) when any
/// does, otherwise all of them; then, among
/// those, the nearest one after the owner, else the nearest one before it.
/// `None` only when no candidate has a body to insert into.
fn pick_test_module<'m>(
    modules: &[&'m GovernedCfgTestModule],
    source: &str,
    owner_name: &str,
    owner_offset: usize,
) -> Option<&'m GovernedCfgTestModule> {
    let insertable = modules
        .iter()
        .copied()
        .filter(|module| module.close_brace_start.is_some())
        .collect::<Vec<_>>();
    let owner_mentions = identifier_offsets(source, owner_name);
    let names_owner = |module: &&GovernedCfgTestModule| {
        module
            .body_start
            .zip(module.close_brace_start)
            .is_some_and(|(start, end)| {
                owner_mentions
                    .iter()
                    .any(|offset| (start..end).contains(offset))
            })
    };
    let referencing = insertable
        .iter()
        .copied()
        .filter(names_owner)
        .collect::<Vec<_>>();
    let candidates = if referencing.is_empty() {
        insertable
    } else {
        referencing
    };
    let after = candidates
        .iter()
        .copied()
        .filter(|module| module.item_start > owner_offset)
        .min_by_key(|module| module.item_start);
    after.or_else(|| {
        candidates
            .iter()
            .copied()
            .filter(|module| module.item_start <= owner_offset)
            .max_by_key(|module| module.item_start)
    })
}

/// Which values a predicate's inputs take.
#[derive(Clone, Copy)]
enum SeamInputs<'a> {
    /// The changed comparison's own boundary. `replaces` says that it tells
    /// the change from a known old condition, so the results are compared.
    /// `copies` lets the other inputs come from an existing test.
    /// `literals` override identifier boundaries with verified separating
    /// values (#22282).
    Boundary {
        replaces: bool,
        copies: bool,
        literals: &'a [(String, String)],
    },
    /// #21814: values off the boundary where the old condition differs.
    Separate(&'a Separation),
}

struct StubBody {
    lines: Vec<String>,
    fill_ins: Vec<String>,
    derived_inputs: Vec<String>,
    receiver_setup: Option<String>,
    input_setup: Option<String>,
}

/// Where the test sits relative to the owner's module, which decides how
/// module-relative paths in the signature are spelled from the test.
#[derive(Clone, Copy)]
enum PathScope<'a> {
    /// An inline test module one level below the owner's module.
    ChildModule,
    /// A `tests/` file that reaches the crate by this name.
    Integration(&'a str),
}

fn stub_body(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    scope_import: &str,
    source: &str,
    path_scope: PathScope<'_>,
    scope: &StubScope<'_>,
    inputs: SeamInputs<'_>,
) -> Result<StubBody, TestStubRefusal> {
    let separation = match inputs {
        SeamInputs::Separate(separation) => Some(separation),
        SeamInputs::Boundary { .. } => None,
    };
    let condition = separation.map(|separation| &separation.condition);
    // `Self` is substituted with the impl type as the owner spells it, and
    // each completed type is respelled for the test once; respelling the
    // impl type first would rebase it twice (`self::S` -> `super::super::S`).
    // Lifetime arguments on the impl type become `'_` (`Parser<'a>` ->
    // `Parser<'_>`), which a `let` annotation accepts and the call infers.
    let (owner_self, owner_trait) = match &signature.container {
        OwnerContainer::Inherent { self_type } => {
            (Some(concrete_type(self_type, None, None)), None)
        }
        OwnerContainer::TraitImpl {
            self_type,
            trait_path,
        } => {
            let self_type = concrete_type(self_type, None, None);
            let trait_path = trait_path
                .as_deref()
                .map(|path| concrete_type(path, Some(&self_type), None));
            (Some(self_type), trait_path)
        }
        OwnerContainer::Free | OwnerContainer::GenericImpl(_) | OwnerContainer::Unsupported(_) => {
            (None, None)
        }
    };
    let owner_self = owner_self.as_deref();
    let owner_trait = owner_trait.as_deref();
    let self_type = owner_self
        .map(|ty| rebase_paths(ty, path_scope).ok_or(TestStubRefusal::ParameterUnsupported))
        .transpose()?;
    let self_type = self_type.as_deref();
    // A trait method is called through its trait, `<Type as Trait>::name`,
    // spelled as the impl header writes the trait; `use super::*` brings the
    // parent's imports, so a trait named by a `use` resolves the same way.
    let qualified_self = match (owner_self, owner_trait) {
        (Some(ty), Some(trait_path)) => Some(
            rebase_paths(&format!("<{ty} as {trait_path}>"), path_scope)
                .ok_or(TestStubRefusal::ParameterUnsupported)?,
        ),
        _ => None,
    };
    // An owner that returns `()` or `Result<(), _>` hands its changed value
    // out through a `&mut` parameter or `&mut self` (#6300), so the stub
    // asserts those after the call. Without one there is nothing to assert
    // on: a bare `()` has no return value, and an unchanged `Ok(())` cannot
    // tell a changed match arm from the old one.
    let has_mut_target = signature.receiver == Some(OwnerReceiver::RefMut)
        || signature
            .params
            .iter()
            .any(|param| strip_mut_reference(&param.ty).is_some());
    let return_type = match signature.return_type.as_deref() {
        Some(ty) => concrete_type(ty, owner_self, owner_trait),
        None if has_mut_target => "()".to_string(),
        None => return Err(TestStubRefusal::NoReturnValue),
    };
    let unit_return = returns_unit(&return_type);
    if unit_return && !has_mut_target {
        if return_type.trim() == "()" {
            return Err(TestStubRefusal::NoReturnValue);
        }
        if seam.kind() == SeamKind::MatchArm {
            return Err(TestStubRefusal::ObserverRequired);
        }
        // Another kind on `Result<(), _>` (an error variant, a boundary that
        // picks `Err`) is still told apart by the result itself.
    }
    if return_type.contains("impl ") {
        return Err(TestStubRefusal::OpaqueReturn);
    }
    let return_type =
        rebase_paths(&return_type, path_scope).ok_or(TestStubRefusal::ParameterUnsupported)?;
    // A parameter named `subject` would shadow the receiver binding.
    let subject = if signature
        .params
        .iter()
        .any(|param| param.name.as_deref() == Some("subject"))
    {
        "ripr_subject"
    } else {
        "subject"
    };

    let mut lines = vec![scope_import.to_string()];
    let mut fill_ins = Vec::new();
    let mut derived_inputs = Vec::new();
    // `(binding, value)` for each input written as a concrete value.
    let mut written_inputs: Vec<(String, String)> = Vec::new();
    let mut receiver_setup = None;
    // #21814: values where the old condition and the changed one differ, when
    // the caller named the old one and the boundary does not separate them.
    let mut boundary = match separation {
        Some(separation) => separation.inputs.clone(),
        None => boundary_inputs(seam, signature),
    };
    // #20286: a boundary input is the parameter's value only where the
    // compared name still holds it. A `let amount = amount * 2;`, a `mut`
    // parameter or an assignment before the comparison moves the boundary
    // away from the value written here, and a constant the owner declares
    // in its own body is a name no test can spell.
    boundary
        .retain(|(binding, value)| boundary_names_hold(source, seam.byte_offset(), binding, value));
    if matches!(path_scope, PathScope::Integration(_)) {
        // A `tests/` file sees crate-root `pub const` items through
        // `use crate_name::*;`. Private, `pub(crate)`, nested-module, and
        // cfg-gated constants stay fill-ins; numeric literals always remain.
        boundary.retain(|(_, value)| {
            let ident = value_name(value);
            ident.starts_with(|c: char| c.is_ascii_digit() || c == '"')
                || crate_public_const_declared(source, ident)
        });
    }

    // #8361: a boundary on a `&str` parameter's length writes a string of
    // exactly that length (a literal, so it holds in either test scope).
    if boundary.is_empty() && separation.is_none() {
        boundary = length_inputs::length_inputs(seam, signature, source);
    }
    if let SeamInputs::Boundary { literals, .. } = inputs {
        for (binding, literal) in literals {
            if let Some(entry) = boundary.iter_mut().find(|(name, _)| name == binding) {
                entry.1 = literal.clone();
            } else {
                boundary.push((binding.clone(), literal.clone()));
            }
        }
    }

    // #8361: a match-arm stub writes the value the changed arm's own pattern
    // names (`Event::Fail`, `2`) for each parameter it decides.
    // The receiver state the arm also needs is named on the receiver line.
    let mut arm_state = Vec::new();
    if seam.kind() == SeamKind::MatchArm {
        let arm = match_inputs::match_arm_inputs(
            seam,
            signature,
            source,
            matches!(path_scope, PathScope::ChildModule),
        );
        boundary.extend(arm.inputs);
        arm_state = arm.state;
    }
    // #15281: a boundary over receiver state (`self.len >= MAX`) is only
    // discriminated when the receiver sits on it; a constructed default
    // (`len == 0`) passes under both comparisons.
    let state_note = if arm_state.is_empty() {
        receiver_boundary_state(seam, signature, subject, condition)
            .map(|state| format!("; for this case, set it so {state}"))
    } else {
        Some(format!(
            "; for this arm, set it so {}",
            arm_state.join(" and ")
        ))
    };

    // #11402: the pushed-into buffer starts empty, so the contents check
    // below reads exactly what this one call pushed.
    let pushed = pushed_buffer_parameter(seam, signature, source);

    // #8361: a boundary stub on a free function or an inherent method or
    // associated function copies the parameters the comparison does not read
    // from an existing test's literal call, so the stub runs on one concrete
    // case.
    let bindings: Vec<String> = signature
        .params
        .iter()
        .enumerate()
        .map(|(index, param)| {
            param
                .name
                .clone()
                .unwrap_or_else(|| format!("arg{}", index + 1))
        })
        .collect();
    // A copied argument can make both versions return the same, so a stub that
    // tells the change from a known old condition copies none.
    let copies = matches!(
        inputs,
        SeamInputs::Boundary {
            replaces: false,
            copies: true,
            ..
        }
    );
    let reused = (copies && seam.kind() == SeamKind::PredicateBoundary && !boundary.is_empty())
        .then(|| {
            let open: Vec<String> = bindings
                .iter()
                .filter(|binding| {
                    !boundary.iter().any(|(name, _)| name == *binding)
                        && pushed.as_ref().is_none_or(|(name, _)| name != *binding)
                })
                .cloned()
                .collect();
            let owner = reused_inputs::OwnerSite {
                source,
                seam_offset: seam.byte_offset(),
                integration_crate: match path_scope {
                    PathScope::ChildModule => None,
                    PathScope::Integration(crate_name) => Some(crate_name),
                },
            };
            reused_inputs::reused_inputs(signature, &bindings, &open, &boundary, &owner, scope)
        })
        .flatten();
    let input_setup = reused.as_ref().map(|reused| {
        let values = reused
            .values
            .iter()
            .map(|(binding, value)| format!("{binding} = {value}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{values}, as in the existing test `{}`", reused.test)
    });

    let receiver = match (signature.receiver, self_type) {
        (Some(receiver), Some(self_type)) => {
            let label = format!(
                "ripr: build the `{self_type}` that `{}` runs on{}",
                signature.name,
                state_note.as_deref().unwrap_or_default()
            );
            let keyword = if receiver == OwnerReceiver::RefMut {
                "let mut"
            } else {
                "let"
            };
            // #8361: a constructor the impl declares (and, preferably, an
            // existing test already calls with literals) builds the
            // receiver; only the inline test module sees private items.
            // Its state may decide another part of a compared condition.
            let decides = !matches!(
                inputs,
                SeamInputs::Boundary {
                    replaces: false,
                    ..
                }
            ) && logical_extent(seam, source).is_some_and(|(is_part, _)| is_part);
            let construction = (matches!(path_scope, PathScope::ChildModule) && !decides)
                .then(|| {
                    receiver::receiver_construction(
                        source,
                        seam.byte_offset(),
                        strip_generic_arguments(self_type),
                        scope,
                    )
                })
                .flatten();
            match construction {
                Some(construction) => {
                    lines.push(format!(
                        "// {}{}",
                        construction.comment(),
                        state_note.as_deref().unwrap_or_default()
                    ));
                    lines.push(format!(
                        "{keyword} {subject}: {self_type} = {};",
                        construction.expression
                    ));
                    receiver_setup = Some(format!(
                        "{subject} = {}, {}{}",
                        construction.expression,
                        construction.origin_text(),
                        state_note.as_deref().unwrap_or_default()
                    ));
                }
                None => {
                    lines.push(format!(
                        "{keyword} {subject}: {self_type} = todo!(\"{}\");",
                        escape(&label)
                    ));
                    fill_ins.push(label);
                }
            }
            Some(subject)
        }
        (Some(_), None) => return Err(TestStubRefusal::OwnerUnsupported),
        (None, _) => None,
    };

    // A `fmt` method of `Display`, `Debug` or another `std::fmt` trait takes
    // a `&mut Formatter`, which a test cannot build on stable Rust and whose
    // written text it cannot read back. The text leaves through formatting
    // the value, so the stub formats `subject` and compares the string.
    if let (Some(subject), Some(spec)) = (
        receiver,
        format_trait_spec(
            signature,
            owner_trait,
            signature.return_type.as_deref().unwrap_or_default(),
            source,
            seam.byte_offset(),
        ),
    ) {
        // `std::format!` behind a block-scoped `extern crate std;` compiles
        // in a `#![no_std]` crate's test too, and the format string reaches
        // the trait impl even when an inherent `fn to_string(&self)` would
        // shadow `ToString::to_string`.
        // #17744: an arm of `match f.align()` runs only when the spec names
        // that alignment, and shows only when the width leaves room to pad.
        let alignment = format_alignment::alignment_flag(seam, signature, source);
        let spec = match alignment {
            Some(flag) => format!(":{flag}width${}", spec.trim_start_matches(':')),
            None => spec.to_string(),
        };
        let rendered = format!("std::format!(\"{{{subject}{spec}}}\")");
        lines.insert(0, "extern crate std;".to_string());
        if let Some(flag) = alignment {
            let label = format!(
                "ripr: choose a width wider than the unpadded text, so the `{flag}` alignment has padding to place"
            );
            lines.push(format!("let width: usize = todo!(\"{}\");", escape(&label)));
            fill_ins.push(label);
        }
        let label = format!(
            "ripr: write the exact text `{rendered}` should produce{}",
            after_predicate_change(
                seam,
                discriminator_hint(seam, &[subject.to_string()], condition)
            )
        );
        lines.push(format!(
            "let expected: &str = todo!(\"{}\");",
            escape(&label)
        ));
        lines.push(format!("assert_eq!({rendered}, expected);"));
        fill_ins.push(label);
        return Ok(StubBody {
            lines,
            fill_ins,
            derived_inputs,
            receiver_setup,
            input_setup,
        });
    }

    if let Some(reused) = &reused {
        let names = reused
            .values
            .iter()
            .map(|(binding, _)| format!("`{binding}`"))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "// ripr: {names} as in the existing test `{}`; change it if this case needs another value",
            reused.test
        ));
    }
    let mut arguments = Vec::new();
    // A free function or inherent method that takes a `&mut Formatter`
    // has no value a test can write for it: `Formatter` has no public
    // constructor, so `let mut f: Formatter = todo!()` could never be
    // filled in (#18827). A trait's own `fmt` method is left to the
    // format-trait rule above and its direct-call fallback.
    let trait_fmt_method =
        signature.name == "fmt" && matches!(signature.container, OwnerContainer::TraitImpl { .. });
    for (param, binding) in signature.params.iter().zip(bindings) {
        if !trait_fmt_method && is_formatter_parameter(&param.ty) {
            return Err(TestStubRefusal::FormatterParameter);
        }
        let declared = impl_stand_in(&param.ty).unwrap_or_else(|| param.ty.clone());
        let ty = rebase_paths(
            &concrete_type(&declared, owner_self, owner_trait),
            path_scope,
        )
        .ok_or(TestStubRefusal::ParameterUnsupported)?;
        let (binding_ty, argument, mutable) = match strip_mut_reference(&ty) {
            Some(inner) => {
                let (owned, argument) = owned_mut_binding(inner.trim(), &binding);
                (owned, argument, true)
            }
            None => (ty.clone(), binding.clone(), false),
        };
        let keyword = if mutable { "let mut" } else { "let" };
        let empty = pushed
            .as_ref()
            .filter(|(name, _)| name == &binding)
            .map(|(_, empty)| empty);
        let copied = reused
            .as_ref()
            .and_then(|reused| reused.values.iter().find(|(name, _)| name == &binding));
        match (empty, boundary.iter().find(|(name, _)| name == &binding)) {
            (Some(empty), _) => {
                lines.push(format!("{keyword} {binding}: {binding_ty} = {empty};"));
            }
            (None, Some((_, value))) => {
                lines.push(format!("{keyword} {binding}: {binding_ty} = {value};"));
                derived_inputs.push(format!("{binding} = {value}"));
                written_inputs.push((binding.clone(), value.clone()));
            }
            (None, None) if copied.is_some() => {
                let value = copied.map(|(_, value)| value.as_str()).unwrap_or_default();
                lines.push(format!("{keyword} {binding}: {binding_ty} = {value};"));
                written_inputs.push((binding.clone(), value.to_string()));
            }
            (None, None) => {
                let label = format!(
                    "ripr: choose `{binding}`{}",
                    input_hint(source, seam, &binding, condition)
                );
                lines.push(format!(
                    "{keyword} {binding}: {binding_ty} = todo!(\"{}\");",
                    escape(&label)
                ));
                fill_ins.push(label);
            }
        }
        arguments.push(argument);
    }
    // The inputs the test chooses, named in the fill-in guidance. A `&mut`
    // parameter is an output the call writes into, not a chosen input; a
    // `&mut self` receiver is still built by the test, so it stays.
    let input_names: Vec<String> = receiver
        .map(str::to_string)
        .into_iter()
        .chain(
            signature
                .params
                .iter()
                .enumerate()
                .filter(|(_, param)| strip_mut_reference(&param.ty).is_none())
                .map(|(index, param)| {
                    param
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("arg{}", index + 1))
                }),
        )
        .collect();

    let call = match (&qualified_self, receiver, self_type) {
        (Some(qualified), receiver, _) => {
            let mut all = Vec::new();
            if let Some(subject) = receiver {
                all.push(match signature.receiver {
                    Some(OwnerReceiver::Ref) => format!("&{subject}"),
                    Some(OwnerReceiver::RefMut) => format!("&mut {subject}"),
                    _ => subject.to_string(),
                });
            }
            all.extend(arguments.iter().cloned());
            format!("{qualified}::{}({})", signature.name, all.join(", "))
        }
        (None, Some(subject), _) => {
            format!("{subject}.{}({})", signature.name, arguments.join(", "))
        }
        // An expression path cannot carry `<'_>` without a turbofish; the
        // impl's lifetimes are inferred, so the bare type path calls it.
        (None, None, Some(self_type)) => format!(
            "{}::{}({})",
            strip_generic_arguments(self_type),
            signature.name,
            arguments.join(", ")
        ),
        (None, None, None) => format!("{}({})", signature.name, arguments.join(", ")),
    };
    let asserts_return = return_type.trim() != "()";
    let variant = match seam.required_discriminator() {
        RequiredDiscriminator::ErrorVariant { variant }
            if seam.kind() == SeamKind::ErrorVariant =>
        {
            variant_pattern(variant, owner_self.map(strip_generic_arguments), path_scope)
                .filter(|_| is_result_type(&return_type))
        }
        _ => None,
    };
    // #13602: a whole-value comparison asserts the owner call inline
    // (`assert_eq!(owner(..), expected)`), the shape the reveal stage ties to
    // the changed line; `let actual = owner(..); assert_eq!(actual, expected)`
    // left the stub's own gap open with `observation_unconfirmed`.
    //
    // Inlining moves the call after the `expected` initializer, so an owner
    // that can mutate its inputs (`&mut self` or a `&mut` argument) keeps the
    // binding: an `expected` the developer derives from post-call state must
    // still read it after the call (#13861 review).
    let mutates_inputs = matches!(signature.receiver, Some(OwnerReceiver::RefMut))
        || arguments
            .iter()
            .any(|argument| argument.starts_with("&mut "));
    let inline_call = asserts_return
        && variant.is_none()
        && !mutates_inputs
        && matches!(
            value_traits(&return_type, source),
            ValueTraits::PartialEqAndDebug
        );
    if !asserts_return {
        lines.push(format!("{call};"));
    } else if !inline_call {
        lines.push(format!("let actual = {call};"));
    }
    match variant {
        _ if !asserts_return => {}
        Some(pattern) => {
            let path = pattern.strip_suffix(" { .. }").unwrap_or(&pattern);
            let payload = match seam.required_discriminator() {
                RequiredDiscriminator::ErrorVariant { variant } => {
                    error_payload::payload(seam.expression(), variant)
                }
                _ => None,
            };
            // #20742: a variant check passes for any payload. Private fields
            // of an error struct can be written only from a child module.
            let whole = payload
                .as_ref()
                .filter(|_| {
                    matches!(path_scope, PathScope::ChildModule)
                        && matches!(
                            value_traits(&return_type, source),
                            ValueTraits::PartialEqAndDebug
                        )
                })
                .and_then(|payload| payload.fill_in(path));
            if let Some((value, labels)) = whole {
                lines.push(format!("assert_eq!(actual, Err({value}));"));
                fill_ins.extend(labels);
            } else {
                lines.push(format!(
                    "assert!(matches!(actual, Err({pattern})), \"expected Err({})\");",
                    escape(&pattern)
                ));
                if let Some(payload) = payload {
                    let label = payload.unchecked_label(path);
                    lines.push(format!("todo!(\"{}\");", escape(&label)));
                    fill_ins.push(label);
                }
            }
        }
        // A value seam, or an error seam whose variant is not a nameable
        // path: assert the whole value the developer writes.
        None => {
            let traits = value_traits(&return_type, source);
            // #8361: when the written inputs decide the owner's path to a
            // constant, the label names what the changed code (and, for a
            // relational boundary, its neighbor operator) returns there. The
            // value is never written as `expected`: the change may be the bug.
            let value_hint = matches!(traits, ValueTraits::PartialEqAndDebug)
                .then(|| {
                    expected_value(
                        seam,
                        signature,
                        source,
                        &written_inputs,
                        matches!(path_scope, PathScope::ChildModule),
                        match inputs {
                            SeamInputs::Boundary {
                                replaces: false, ..
                            } => Replaced::Unknown,
                            SeamInputs::Boundary { replaces: true, .. } => Replaced::AtBoundary,
                            SeamInputs::Separate(separation) => Replaced::By(&separation.old),
                        },
                    )
                })
                .flatten();
            if seam.kind() == SeamKind::PredicateBoundary
                && value_hint
                    .as_ref()
                    .is_some_and(expected_value::ExpectedHint::same_boundary_output)
            {
                return Err(TestStubRefusal::SameBoundaryOutput);
            }
            let hint = if !derived_inputs.is_empty() {
                format!(" for {}", inputs_text(&written_inputs))
            } else if value_hint.is_some()
                && matches!(
                    seam.required_discriminator(),
                    RequiredDiscriminator::ReturnValue { .. }
                )
            {
                // The value note below already says what the changed code
                // returns, so the changed code is not quoted twice.
                chosen_inputs_text(&input_names)
            } else {
                discriminator_hint(seam, &input_names, condition)
            };
            let hint = after_predicate_change(seam, hint);
            let label = match traits {
                ValueTraits::Unknown => format!(
                    "ripr: assert that `actual` is the value `{}` should return{hint}",
                    signature.name
                ),
                ValueTraits::PartialEqAndDebug => format!(
                    "ripr: write the value `{}` should return{hint}",
                    signature.name
                ),
            };
            let hint = value_hint;
            let label = match hint {
                Some(hint) => {
                    let neighbor = hint
                        .neighbor
                        .map(|(instead, value)| format!("; {instead} it returns {value}"))
                        .unwrap_or_default();
                    format!(
                        "{label} (the changed code returns {}{neighbor}; keep the intended one)",
                        hint.changed
                    )
                }
                None => label,
            };
            match traits {
                ValueTraits::PartialEqAndDebug => {
                    lines.push(format!(
                        "let expected: {return_type} = todo!(\"{}\");",
                        escape(&label)
                    ));
                    let observed = if inline_call { call.as_str() } else { "actual" };
                    lines.push(format!("assert_eq!({observed}, expected);"));
                    fill_ins.push(label);
                }
                ValueTraits::Unknown => {
                    lines.push("let _ = &actual;".to_string());
                    lines.push(format!("todo!(\"{}\");", escape(&label)));
                    fill_ins.push(label);
                }
            }
        }
    }
    if unit_return {
        let mut targets = Vec::new();
        if let (Some(OwnerReceiver::RefMut), Some(subject), Some(self_type)) =
            (signature.receiver, receiver, self_type)
        {
            targets.push((subject.to_string(), self_type.to_string()));
        }
        for (index, param) in signature.params.iter().enumerate() {
            let Some(inner) = strip_mut_reference(&param.ty) else {
                continue;
            };
            let binding = param
                .name
                .clone()
                .unwrap_or_else(|| format!("arg{}", index + 1));
            let ty = rebase_paths(
                &concrete_type(inner.trim(), owner_self, owner_trait),
                path_scope,
            )
            .ok_or(TestStubRefusal::ParameterUnsupported)?;
            targets.push((binding, ty));
        }
        let hint = if derived_inputs.is_empty() {
            discriminator_hint(seam, &input_names, condition)
        } else {
            format!(" for {}", inputs_text(&written_inputs))
        };
        let hint = after_predicate_change(seam, hint);
        for (binding, ty) in targets {
            let label = if pushed.as_ref().is_some_and(|(name, _)| name == &binding) {
                format!(
                    "ripr: write the full contents `{binding}` should hold after `{}` runs",
                    signature.name
                )
            } else {
                format!(
                    "ripr: write the value `{binding}` should hold after `{}` runs{hint}; delete the assertion for a `&mut` input the change does not reach",
                    signature.name
                )
            };
            // An unsized `&mut [T]` or `&mut str` target is bound as an owned
            // `Vec<T>` or `String` above; a bare `let expected: [T]` does not
            // compile, so the expected value takes the same owned type. The
            // element type decides whether it can be compared.
            let (ty, compared) = owned_expected_type(&ty);
            match value_traits(&compared, source) {
                ValueTraits::PartialEqAndDebug => {
                    lines.push(format!(
                        "let expected_{binding}: {ty} = todo!(\"{}\");",
                        escape(&label)
                    ));
                    lines.push(format!("assert_eq!({binding}, expected_{binding});"));
                }
                ValueTraits::Unknown => {
                    lines.push(format!("let _ = &{binding};"));
                    lines.push(format!("todo!(\"{}\");", escape(&label)));
                }
            }
            fill_ins.push(label);
        }
    }
    Ok(StubBody {
        lines,
        fill_ins,
        derived_inputs,
        receiver_setup,
        input_setup,
    })
}

/// Whether `ty` is `()` or a `Result` whose success type is `()`, so the
/// call's changed value can leave only through a `&mut` input.
fn returns_unit(ty: &str) -> bool {
    let ty = ty.trim();
    if ty == "()" {
        return true;
    }
    if !is_result_type(ty) {
        return false;
    }
    let Some((_, rest)) = ty.split_once('<') else {
        return false;
    };
    let mut depth = 0usize;
    let mut first = String::new();
    for c in rest.chars() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' if depth == 0 => break,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => break,
            _ => {}
        }
        first.push(c);
    }
    first.trim() == "()"
}

fn render_test_fn(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    test_name: &str,
    body: &StubBody,
    indent: &str,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{indent}// ripr: discriminate `{}` in `{}` ({}:{}).\n",
        one_line(seam.expression()),
        signature.name,
        seam.file().display().to_string().replace('\\', "/"),
        seam.display_line()
    ));
    out.push_str(&format!("{indent}#[test]\n"));
    if !body.fill_ins.is_empty() {
        out.push_str(&format!(
            "{indent}#[allow(unreachable_code)] // delete with the last todo!()\n"
        ));
    }
    out.push_str(&format!("{indent}fn {test_name}() {{\n"));
    for line in &body.lines {
        out.push_str(&format!("{indent}    {line}\n"));
    }
    out.push_str(&format!("{indent}}}\n"));
    out
}

/// #11402: for a side-effect seam that pushes into a `&mut Vec<..>` or
/// `&mut String` parameter of a free function, that parameter's name and a
/// fresh, empty value for it. The owner must be exactly the shape the
/// propagation rule follows (`sole_pushed_buffer_at`, the one owner of that
/// decision): its only statement is one unconditional push into that
/// parameter, so a conditional push or a local that shadows the parameter
/// is refused. `None` for any other seam or owner, and when the owner's
/// file declares its own `Vec` or `String`, so the stub never names a type
/// other than the standard one.
fn pushed_buffer_parameter(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
) -> Option<(String, String)> {
    if seam.kind() != SeamKind::SideEffect
        || !matches!(signature.container, OwnerContainer::Free)
        || signature.receiver.is_some()
        || crate::analysis::classify::file_shadows_buffer_types(source)
    {
        return None;
    }
    let receiver =
        crate::analysis::classify::direct_collection_mutation_receiver(seam.expression())?;
    signature
        .params
        .iter()
        .find(|parameter| parameter.name.as_deref() == Some(receiver))?;
    let string =
        crate::analysis::classify::sole_pushed_buffer_at(source, seam.byte_offset(), receiver)?;
    let empty = if string {
        "String::new()"
    } else {
        "Vec::new()"
    };
    Some((receiver.to_string(), empty.to_string()))
}

/// `name = value` for each written input, for a fill-in label.
fn inputs_text(inputs: &[(String, String)]) -> String {
    inputs
        .iter()
        .map(|(binding, value)| format!("{binding} = {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Concrete boundary inputs from a single comparison over integer
/// parameters. `x OP 10` sets `x = 10`; `a OP b` sets both to `100`; `x OP
/// LIMIT` sets `x = LIMIT`. Anything else stays a `todo!()`.
/// When `--was` established a separating input but the stub body took the new
/// boundary (`v = LIMIT` instead of a literal that tells the versions apart),
/// keep the separating hint in `derived_inputs` (#22282).
fn separating_boundary_literals(
    compared: Option<&(&str, separating::Comparison)>,
    seam: &RepoSeam,
    source: &str,
) -> Vec<(String, String)> {
    let Some((was, separating::Comparison::Differ(choices))) = compared else {
        return Vec::new();
    };
    let new = seam.expression().trim();
    let new = new.strip_prefix("if ").unwrap_or(new).trim();
    if let Some(literal) = comparison_with_file_const_limits(new, source) {
        if let Some((left, value)) = super::classify::threshold_move_separating_input(was, &literal)
        {
            if let Some(inputs) = separating::writable_inputs_for_compared_quantity(&left, value) {
                return inputs;
            }
            if left
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                && !left.contains('.')
            {
                return vec![(left, value.to_string())];
            }
        }
    }
    choices
        .iter()
        .filter_map(|choice| choice.as_ref())
        .find(|separation| !separation.inputs.is_empty())
        .map(|separation| separation.inputs.clone())
        .unwrap_or_default()
}

fn prefer_separating_derived_inputs(
    body: &mut StubBody,
    compared: Option<&(&str, separating::Comparison)>,
    seam: &RepoSeam,
    source: &str,
) {
    let hints = separating_boundary_literals(compared, seam, source);
    if hints.is_empty() {
        return;
    }
    for (binding, value) in &hints {
        let hint = format!("{binding} = {value}");
        if body
            .derived_inputs
            .iter()
            .any(|derived| derived.starts_with(&format!("{binding} = ")))
        {
            body.derived_inputs
                .retain(|derived| !derived.starts_with(&format!("{binding} = ")));
            body.derived_inputs.push(hint);
        } else if !body.derived_inputs.contains(&hint) {
            body.derived_inputs.push(hint);
        }
    }
}

fn predicate_comparison_text(expression: &str) -> &str {
    let text = expression.trim();
    let text = text.strip_prefix("if ").unwrap_or(text).trim();
    text.split('{').next().unwrap_or(text).trim()
}

fn comparison_with_file_const_limits(expression: &str, source: &str) -> Option<String> {
    let comparison = single_comparison(predicate_comparison_text(expression))?;
    let name = [comparison.lhs.as_str(), comparison.rhs.as_str()]
        .into_iter()
        .find(|operand| {
            let ident = operand.trim();
            ident
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_uppercase() || ch == '_')
                && ident
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })?;
    let limit = file_const_plain_integer(source, name.trim())?;
    Some(super::repair_route::substitute_named_constant_limit(
        expression,
        name.trim(),
        limit,
    ))
}

fn file_const_plain_integer(source: &str, name: &str) -> Option<i128> {
    super::repair_route::file_const_plain_integer(source, name)
}

fn boundary_inputs(seam: &RepoSeam, signature: &OwnerSignature) -> Vec<(String, String)> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return Vec::new();
    }
    let Some(comparison) = single_comparison(seam.expression()) else {
        return Vec::new();
    };
    let integer_param = |operand: &str| -> Option<&OwnerParam> {
        signature.params.iter().find(|param| {
            param.name.as_deref() == Some(operand.trim()) && is_integer_type(&param.ty)
        })
    };
    let lhs = comparison.lhs.trim();
    let rhs = comparison.rhs.trim();
    match (integer_param(lhs), integer_param(rhs)) {
        (Some(left), Some(right)) if left.ty.trim() == right.ty.trim() => vec![
            (lhs.to_string(), "100".to_string()),
            (rhs.to_string(), "100".to_string()),
        ],
        (Some(param), None) => boundary_value(rhs, &param.ty)
            .map(|value| vec![(lhs.to_string(), value)])
            .unwrap_or_default(),
        (None, Some(param)) => boundary_value(lhs, &param.ty)
            .map(|value| vec![(rhs.to_string(), value)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The node's tokens with one space between them, without comments.
fn spaced_tokens(node: &ra_ap_syntax::SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            !matches!(
                token.kind(),
                ra_ap_syntax::SyntaxKind::WHITESPACE | ra_ap_syntax::SyntaxKind::COMMENT
            )
        })
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The constant or literal a written value starts with: `10` for `-10`,
/// `LIMIT` for `LIMIT + 1`.
fn value_name(value: &str) -> &str {
    let value = value.trim_start_matches('-');
    value.split_once(' ').map_or(value, |(name, _)| name)
}

/// Whether `binding` is still the owner's parameter where the comparison at
/// `offset` reads it (no `mut`, rebinding, assignment or local item of the
/// name before it), and `value`, when it names something rather than being
/// a literal, is not an item, import or binding of the owner's own body. Fails
/// closed when the source does not parse or no `fn` holds the offset.
fn boundary_names_hold(source: &str, offset: usize, binding: &str, value: &str) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let Ok(at) = ra_ap_syntax::TextSize::try_from(offset) else {
        return false;
    };
    let Some(owner) = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains(at))
        .max_by_key(|function| function.syntax().text_range().start())
    else {
        return false;
    };
    let value = value_name(value);
    // A quoted value is the string a length boundary picks.
    let literal = value.starts_with(|c: char| c.is_ascii_digit() || c == '"');
    let file = parse.tree();
    // A standard macro (`debug_assert!(rate > 0)`) that this file does not
    // redefine or import, with no assignment, `let` or `mut` among its
    // tokens, cannot rebind or assign the name, so it does not count.
    let harmless_macro = |node: &ra_ap_syntax::SyntaxNode| {
        let Some(call) = ast::MacroCall::cast(node.clone()) else {
            return false;
        };
        let Some(called) = call
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| {
                path.segment()
                    .and_then(|segment| segment.name_ref())
                    .map(|name| match_inputs::unraw(name.text()).to_string())
            })
        else {
            return false;
        };
        if !reused_inputs::STANDARD_MACROS.contains(&called.as_str()) {
            return false;
        }
        let replaced = file.syntax().descendants().any(|item| {
            let named = |name: Option<String>| {
                name.is_some_and(|name| match_inputs::unraw(&name) == called)
            };
            if matches!(item.kind(), SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF) {
                return named(
                    item.children()
                        .find_map(ast::Name::cast)
                        .map(|n| n.text().to_string()),
                );
            }
            if let Some(rename) = ast::Rename::cast(item.clone()) {
                return named(rename.name().map(|n| n.text().to_string()));
            }
            ast::UseTree::cast(item).is_some_and(|tree| {
                named(
                    tree.path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|n| n.text().to_string()),
                )
            })
        });
        let writes = call.token_tree().is_some_and(|tree| {
            tree.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| {
                    matches!(
                        token.kind(),
                        SyntaxKind::EQ
                            | SyntaxKind::PLUSEQ
                            | SyntaxKind::MINUSEQ
                            | SyntaxKind::STAREQ
                            | SyntaxKind::SLASHEQ
                            | SyntaxKind::PERCENTEQ
                            | SyntaxKind::AMPEQ
                            | SyntaxKind::PIPEEQ
                            | SyntaxKind::CARETEQ
                            | SyntaxKind::SHLEQ
                            | SyntaxKind::SHREQ
                            | SyntaxKind::LET_KW
                            | SyntaxKind::MUT_KW
                    )
                })
        });
        !replaced && !writes
    };
    let stable = |name: &str| {
        // A `mut` parameter or a body-level item of the name (offset 0
        // skips the shared helper's own scan), then a rebinding, assignment
        // or macro naming it that ends before the comparison. An assignment
        // that holds the comparison (`hit[usize::from(rate >= 10_000)] =
        // ..`) reads the parameter first, so it does not count.
        !match_inputs::unstable_before_offset(&owner, name, ra_ap_syntax::TextSize::from(0))
            && !owner.body().is_some_and(|body| {
                body.syntax()
                    .descendants()
                    .filter(|node| node.text_range().end() <= at)
                    .any(|node| {
                        match_inputs::binds_or_assigns(&node, name) && !harmless_macro(&node)
                    })
            })
    };
    stable(binding)
        && (literal || (stable(value) && !match_inputs::only_a_body_glob_names(&owner, value)))
}

/// True when `name` is a crate-root `pub const` in `source`. Nested-module,
/// `pub(crate)`, private, and cfg-gated constants are not established as
/// visible from a `tests/` file: integration tests compile the library
/// without `cfg(test)`, and feature/target activation is not known
/// statically. Parse-backed: braces inside strings and comments cannot
/// promote a nested item. An unparseable file fails closed (fill-in).
fn crate_public_const_declared(source: &str, name: &str) -> bool {
    if name.is_empty()
        || !name.starts_with(|c: char| c.is_ascii_uppercase())
        || !name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    {
        return false;
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    parse
        .tree()
        .syntax()
        .children()
        .filter_map(ast::Const::cast)
        .any(|constant| {
            crate_root_pub_visibility(constant.syntax())
                && !has_cfg_gate(&constant)
                && constant.name().is_some_and(|bound| bound.text() == name)
        })
}

fn has_cfg_gate(item: &impl ast::HasAttrs) -> bool {
    item.attrs().any(|attr| {
        let text = attr
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>();
        let body = text
            .strip_prefix("#![")
            .or_else(|| text.strip_prefix("#["))
            .unwrap_or(&text);
        body.starts_with("cfg(") || body.starts_with("cfg_attr(")
    })
}

fn crate_root_pub_visibility(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.children()
        .find_map(ast::Visibility::cast)
        .is_some_and(|vis| vis.syntax().text() == "pub")
}

fn boundary_value(operand: &str, ty: &str) -> Option<String> {
    let signed = ty.trim().starts_with('i');
    let (negative, digits) = match operand.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, operand),
    };
    if negative && !signed {
        return None;
    }
    if digits.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        let literal = strip_integer_suffix(digits)?;
        if !literal.chars().all(|c| c.is_ascii_digit() || c == '_') {
            return None;
        }
        return Some(if negative {
            format!("-{literal}")
        } else {
            literal
        });
    }
    let is_const = !negative
        && digits
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
        && digits
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if is_const {
        return None;
    }
    None
}

fn strip_integer_suffix(literal: &str) -> Option<String> {
    const SUFFIXES: [&str; 12] = [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8",
    ];
    let trimmed = SUFFIXES
        .iter()
        .find_map(|suffix| literal.strip_suffix(suffix))
        .unwrap_or(literal)
        .trim_end_matches('_');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// What the stub can assume about a return type when comparing values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ValueTraits {
    /// `assert_eq!` on the value compiles.
    PartialEqAndDebug,
    Unknown,
}

/// Whether every named type in `ty` is known to have `PartialEq` and `Debug`:
/// std types ripr knows implement `PartialEq` and `Debug` when their
/// arguments do, and types defined in the owner file whose derives or
/// impls name the traits. Anything else is `Unknown`, so no generated
/// comparison depends on a trait ripr cannot see.
fn value_traits(ty: &str, source: &str) -> ValueTraits {
    const STD: [&str; 33] = [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64", "bool", "char", "str", "String", "Option", "Result", "Vec", "VecDeque",
        "Box", "Rc", "Arc", "Cow", "Ordering", "Duration", "PathBuf", "HashMap", "HashSet",
        "BTreeMap", "BTreeSet",
    ];
    // A qualified path (`io::Error`, `crate::Out`) may name a type other
    // than the same-named one ripr can see, so it is never assumed.
    if ty.contains("::") {
        return ValueTraits::Unknown;
    }
    let chars = ty.char_indices().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        let (start, c) = chars[index];
        if !(c.is_alphanumeric() || c == '_') {
            index += 1;
            continue;
        }
        let mut end_index = index;
        while end_index < chars.len()
            && (chars[end_index].1.is_alphanumeric() || chars[end_index].1 == '_')
        {
            end_index += 1;
        }
        let end = chars.get(end_index).map_or(ty.len(), |(at, _)| *at);
        let word = &ty[start..end];
        index = end_index;
        if ty[..start].ends_with('\'')
            || word == "_"
            || word == "mut"
            || word.starts_with(|c: char| c.is_ascii_digit())
        {
            continue;
        }
        if STD.contains(&word) {
            // A local item or import with a std name (`type Result<T> = ..`,
            // `struct Duration`, `use crate::time::Duration`) shadows it; an
            // alias can hide a non-comparable error type. `Result` must also show both type arguments.
            if super::syntax::fn_signature::shadows_type_name(source, word)
                || (word == "Result" && top_level_type_arguments(&ty[end..]) != Some(2))
            {
                return ValueTraits::Unknown;
            }
            continue;
        }
        let traits =
            super::syntax::fn_signature::local_type_traits(source, word).unwrap_or_default();
        let has = |name: &str| traits.iter().any(|item| item == name);
        if !(has("PartialEq") && has("Debug")) {
            return ValueTraits::Unknown;
        }
    }
    ValueTraits::PartialEqAndDebug
}

/// The number of top-level type arguments in the `<..>` list that starts
/// `rest`, or `None` when `rest` does not start with one.
fn top_level_type_arguments(rest: &str) -> Option<usize> {
    let inner = rest.trim_start().strip_prefix('<')?;
    let mut depth = 0usize;
    let mut arguments = 1;
    for c in inner.chars() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' if depth == 0 => return Some(arguments),
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => arguments += 1,
            _ => {}
        }
    }
    None
}

/// Whether `ty` is a `Result` (`Result<..>`, `io::Result<..>`, ...), so an
/// `Err(..)` pattern can match it.
fn is_result_type(ty: &str) -> bool {
    let head = ty.split('<').next().unwrap_or_default().trim();
    head.rsplit("::").next() == Some("Result") && ty.contains('<')
}

/// Respell module-relative paths in `ty` for where the test sits. In a
/// child test module `self::` becomes `super::` and a leading `super::`
/// gains one more; a `tests/` file reaches `crate::` by the crate name and
/// cannot reach `self::` or `super::` at all (`None`).
fn rebase_paths(ty: &str, scope: PathScope<'_>) -> Option<String> {
    let mut out = String::new();
    let mut index = 0;
    while index < ty.len() {
        let rest = &ty[index..];
        let starts_path = ty[..index]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == ':'));
        if starts_path {
            let rewritten = match (scope, rest) {
                (PathScope::ChildModule, _) if rest.starts_with("self::") => {
                    Some(("self::".len(), "super::".to_string()))
                }
                (PathScope::ChildModule, _) if rest.starts_with("super::") => {
                    Some(("super::".len(), "super::super::".to_string()))
                }
                (PathScope::Integration(_), _)
                    if rest.starts_with("self::") || rest.starts_with("super::") =>
                {
                    return None;
                }
                (PathScope::Integration(name), _) if rest.starts_with("crate::") => {
                    Some(("crate::".len(), format!("{name}::")))
                }
                _ => None,
            };
            if let Some((consumed, replacement)) = rewritten {
                out.push_str(&replacement);
                index += consumed;
                continue;
            }
        }
        let c = rest.chars().next()?;
        out.push(c);
        index += c.len_utf8();
    }
    Some(out)
}

fn is_integer_type(ty: &str) -> bool {
    matches!(
        ty.trim(),
        "u8" | "u16"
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
    )
}

/// Replace `Self` with the impl type and named lifetimes with `'_`, so the
/// type can annotate a `let` inside a test. In a trait impl an associated
/// type `Self::Name` becomes `<Type as Trait>::Name`, since `Type::Name`
/// is ambiguous outside the impl.
/// A parameter typed `impl Into<T>` accepts `T` itself (`T: Into<T>`), and
/// `impl AsRef<str>` / `impl AsRef<[u8]>` accept `&str` / `&[u8]`, so the stub
/// declares the local with that concrete type and the call site compiles
/// unchanged. `AsRef` is limited to the primitive targets because a local
/// `Path` or `OsStr` could shadow the std type and `&Local` need not
/// implement `AsRef<Local>`. Any other `impl Trait` stays refused.
fn impl_stand_in(ty: &str) -> Option<String> {
    let ty = ty.trim();
    let (head, rest) = if let Some(rest) = ty.strip_prefix("impl Into<") {
        ("", rest)
    } else {
        let rest = ty.strip_prefix("impl AsRef<")?;
        ("&", rest)
    };
    let inner = rest.strip_suffix('>')?.trim();
    let plain = !inner.is_empty()
        && !inner.contains("impl ")
        && !inner.contains('>')
        && !inner.contains('<')
        && !inner.contains('\'')
        && !inner.contains('&');
    if !plain {
        return None;
    }
    if head == "&" && !matches!(inner, "str" | "[u8]") {
        return None;
    }
    Some(format!("{head}{inner}"))
}

fn is_unsupported_impl(ty: &str) -> bool {
    ty.contains("impl ") && impl_stand_in(ty).is_none()
}

fn concrete_type(ty: &str, self_type: Option<&str>, trait_path: Option<&str>) -> String {
    let mut out = String::new();
    let mut chars = ty.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push_str(if name == "static" { "'static" } else { "'_" });
            continue;
        }
        out.push(c);
    }
    let out = match trait_path {
        Some(trait_path) => {
            let qualified = format!("<Self as {trait_path}>::");
            let mut rewritten = String::new();
            let mut rest = out.as_str();
            while let Some(index) = rest.find("Self::") {
                let starts_path = rest[..index]
                    .chars()
                    .next_back()
                    .or_else(|| rewritten.chars().next_back())
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == ':'));
                rewritten.push_str(&rest[..index]);
                rewritten.push_str(if starts_path { &qualified } else { "Self::" });
                rest = &rest[index + "Self::".len()..];
            }
            rewritten.push_str(rest);
            rewritten
        }
        None => out,
    };
    match self_type {
        Some(self_type) => replace_word(&out, "Self", self_type),
        None => out,
    }
}

/// `Parser<'_>` -> `Parser`: the type path an expression can name directly.
/// Only lifetime arguments reach here, so dropping them loses nothing the
/// compiler cannot infer.
fn strip_generic_arguments(ty: &str) -> &str {
    ty.split('<').next().unwrap_or(ty).trim()
}

fn replace_word(text: &str, word: &str, replacement: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(index) = rest.find(word) {
        let before = rest[..index].chars().next_back();
        let after = rest[index + word.len()..].chars().next();
        let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        out.push_str(&rest[..index]);
        if boundary(before) && boundary(after) {
            out.push_str(replacement);
        } else {
            out.push_str(word);
        }
        rest = &rest[index + word.len()..];
    }
    out.push_str(rest);
    out
}

/// The owned local and call argument for a `&mut <inner>` parameter. A bare
/// `let x: <inner>` is only sound when `<inner>` is sized, so unsized targets
/// get an owned stand-in that the `&mut` argument coerces to: `[T]` a
/// `Vec<T>`, `str` a `String`, and `dyn Trait` a `Box<dyn Trait>` reborrowed
/// through `&mut *x`.
fn owned_mut_binding(inner: &str, binding: &str) -> (String, String) {
    // `&mut (dyn A + B)` parenthesizes the object type.
    let inner = match inner
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        Some(object) if object.trim_start().starts_with("dyn ") => object.trim(),
        _ => inner,
    };
    if let Some(element) = inner
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .filter(|element| !is_array_length_suffix(element))
    {
        return (
            format!("std::vec::Vec<{}>", element.trim()),
            format!("&mut {binding}"),
        );
    }
    if inner == "str" {
        return ("std::string::String".to_string(), format!("&mut {binding}"));
    }
    if inner.starts_with("dyn ") {
        return (
            format!("std::boxed::Box<{inner}>"),
            format!("&mut *{binding}"),
        );
    }
    (inner.to_string(), format!("&mut {binding}"))
}

/// The type of the expected value for a `&mut <inner>` target, and the type
/// whose traits decide whether it can be asserted with `assert_eq!`. A slice
/// or `str` target is held in the owned stand-in [`owned_mut_binding`] binds
/// (`Vec<T>`, `String`), which compares as its element type or `str` does;
/// any other target keeps its own type.
fn owned_expected_type(inner: &str) -> (String, String) {
    if let Some(element) = inner
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .filter(|element| !is_array_length_suffix(element))
    {
        let element = element.trim();
        return (format!("std::vec::Vec<{element}>"), element.to_string());
    }
    if inner == "str" {
        return ("std::string::String".to_string(), inner.to_string());
    }
    (inner.to_string(), inner.to_string())
}

/// True when the text between the outer brackets of `[..]` is `T; N`, a
/// sized array, rather than a slice element that merely contains an array
/// (`[u8; 4]` inside `[[u8; 4]]`): a `;` at bracket depth zero.
fn is_array_length_suffix(element: &str) -> bool {
    let mut depth = 0usize;
    element.chars().any(|c| match c {
        '[' | '(' | '<' => {
            depth += 1;
            false
        }
        ']' | ')' | '>' => {
            depth = depth.saturating_sub(1);
            false
        }
        ';' => depth == 0,
        _ => false,
    })
}

/// The referent of a `&mut T`, `&'_ mut T` or `&'a mut T` parameter type.
fn strip_mut_reference(ty: &str) -> Option<&str> {
    let rest = ty.strip_prefix('&')?.trim_start();
    let rest = match rest.strip_prefix('\'') {
        Some(lifetime) => lifetime
            .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_')
            .trim_start(),
        None => rest,
    };
    rest.strip_prefix("mut ").map(str::trim)
}

/// `Error::Variant` (optionally written as `Err(Error::Variant(..))`) as a
/// `matches!` pattern spelled from the test's scope. Anything that is not a
/// path ending in an upper-case segment is not a nameable variant, and a
/// `Self::` path needs the impl type to respell it.
fn variant_pattern(variant: &str, self_type: Option<&str>, scope: PathScope<'_>) -> Option<String> {
    let text = variant.trim();
    let text = text.strip_prefix("Err(").unwrap_or(text);
    let path = text.split(['(', '{', ' ', ')']).next().unwrap_or_default();
    let segments = path.split("::").collect::<Vec<_>>();
    let valid = segments.iter().all(|segment| {
        !segment.is_empty() && segment.chars().all(|c| c.is_alphanumeric() || c == '_')
    }) && segments
        .last()
        .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()));
    if !valid {
        return None;
    }
    let path = match (segments.first(), self_type) {
        // `Self::Variant` names a variant of the impl type; a longer
        // `Self::Assoc::Variant` goes through an associated type the
        // pattern cannot spell, so the whole value is asserted instead.
        (Some(&"Self"), _) if segments.len() != 2 => return None,
        (Some(&"Self"), Some(self_type)) => replace_word(path, "Self", self_type),
        (Some(&"Self"), None) => return None,
        _ => path.to_string(),
    };
    let path = rebase_paths(&path, scope)?;
    Some(format!("{path} {{ .. }}"))
}

fn input_hint(
    source: &str,
    seam: &RepoSeam,
    binding: &str,
    condition: Option<&Condition>,
) -> String {
    match seam.required_discriminator() {
        RequiredDiscriminator::BoundaryValue { description }
            if boundary_reads::reads_parameter(
                source,
                seam.byte_offset(),
                description,
                binding,
            ) =>
        {
            match boundary_condition(seam, condition) {
                Some(boundary) => format!(" so that {boundary}"),
                None => format!(" so that {}", one_line(description)),
            }
        }
        RequiredDiscriminator::ErrorVariant { variant } if !variant.trim().is_empty() => {
            format!(" so the call returns {}", one_line(variant))
        }
        RequiredDiscriminator::MatchArmTaken { arm } if !arm.trim().is_empty() => {
            format!(" so the `{}` arm runs", one_line(arm))
        }
        _ => beside::ask(source, seam, binding),
    }
}

/// #11551: an advisory description of the proof a person (or a Kani, property
/// or contract harness) would write for a changed relational boundary. It is
/// derived from the written predicate only and symbolic: the witness inputs
/// are relations over the operands, never values ripr claims to have verified.
/// Nothing here feeds classification, `task`, or the edit cage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProofObligation {
    pub(crate) kind: &'static str,
    pub(crate) function: String,
    pub(crate) changed_predicate: String,
    pub(crate) witness_inputs: Vec<String>,
    pub(crate) property_skeleton: String,
    pub(crate) limits: Vec<&'static str>,
}

/// Boundary obligation for a Rust `PredicateBoundary` seam whose whole
/// expression is one `<`, `<=`, `>` or `>=` comparison. Everything else
/// (compound conditions, equality, other seam kinds, non-Rust files) is `None`
/// and the packet simply omits the member.
pub(crate) fn proof_obligation_for(seam: &RepoSeam) -> Option<ProofObligation> {
    if seam.kind() != SeamKind::PredicateBoundary
        || seam.file().extension().and_then(|ext| ext.to_str()) != Some("rs")
    {
        return None;
    }
    let comparison = single_comparison(seam.expression())?;
    if !matches!(comparison.op.as_str(), "<" | "<=" | ">" | ">=") {
        return None;
    }
    // Source text is kept verbatim: collapsing whitespace would change a string
    // literal operand (`"a  b"`). A multi-line spelling gets no obligation
    // rather than a rewritten one.
    let (lhs, rhs, predicate) = (
        comparison.lhs.trim(),
        comparison.rhs.trim(),
        seam.expression().trim(),
    );
    if [lhs, rhs, predicate].iter().any(|text| text.contains('\n')) {
        return None;
    }
    // The skeleton interpolates operands into a `/* … */` comment. A `*/` (for
    // example inside a string literal operand) ends it early, and a `/*` opens
    // a nested comment (block comments nest) that the closer never balances.
    if [lhs, rhs, predicate]
        .iter()
        .any(|text| text.contains("*/") || text.contains("/*"))
    {
        return None;
    }
    let owner = seam.owner().to_string();
    Some(ProofObligation {
        kind: "boundary",
        function: owner.clone(),
        changed_predicate: predicate.to_string(),
        witness_inputs: vec![
            format!("{lhs} just below {rhs}"),
            format!("{lhs} == {rhs}"),
            format!("{lhs} just above {rhs}"),
        ],
        property_skeleton: format!(
            "#[kani::proof] fn check_{name}_boundary() {{ /* bind {lhs} and {rhs} with kani::any(), \
             kani::assume({lhs} == {rhs}), call {name}, assert the exact result the spec requires */ }}",
            name = owner.rsplit("::").next().unwrap_or(&owner),
        ),
        limits: vec![
            "advisory: derived from the written predicate only; it does not change the class or whether a repair is offered",
            "witness inputs are relations over the operands, not verified values",
            "the old predicate is not compared; pick the exact expected result from the specification",
        ],
    })
}

/// What a predicate's inputs must satisfy: the condition that tells the
/// change from the old code when that is known (#21814), else the boundary.
fn boundary_condition(seam: &RepoSeam, condition: Option<&Condition>) -> Option<String> {
    condition
        .map(Condition::text)
        .or_else(|| relational_boundary(seam))
        .or_else(|| logical_split(seam))
        .or_else(|| logical_chain(seam))
}

/// The input condition that tells a relational boundary from its neighbor.
/// `a > b` and `a >= b` (or `<`, `<=`) differ only where the operands are
/// equal, so a test that picks inputs satisfying the changed comparison
/// itself (`a > b`) passes under both; the discriminating inputs are the
/// equal ones.
fn relational_boundary(seam: &RepoSeam) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let comparison = single_comparison(seam.expression())?;
    matches!(comparison.op.as_str(), "<" | "<=" | ">" | ">=").then(|| {
        format!(
            "{} == {} (where `{}` and its neighbor differ)",
            one_line(comparison.lhs.trim()),
            one_line(comparison.rhs.trim()),
            comparison.op
        )
    })
}

/// #15281: the receiver state a relational boundary over `self` needs,
/// respelled on the stub's receiver binding (`subject.len == MAX`). `None`
/// when the comparison does not read the receiver, or when it also reads a
/// parameter: that parameter's own fill-in (`choose n so that self.tokens ==
/// n`) already reaches the boundary without changing the receiver.
fn receiver_boundary_state(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    subject: &str,
    condition: Option<&Condition>,
) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let (state, rest) = match condition {
        Some(condition) => {
            let (code, rest) = condition.code()?;
            (code.to_string(), rest)
        }
        None => {
            let comparison = single_comparison(seam.expression())?;
            if !matches!(comparison.op.as_str(), "<" | "<=" | ">" | ">=") {
                return None;
            }
            let state = format!(
                "{} == {}",
                one_line(comparison.lhs.trim()),
                one_line(comparison.rhs.trim())
            );
            (state, String::new())
        }
    };
    // A parameter is read only by an unqualified mention: `self.len` names a
    // field, not a `len` parameter.
    let reads_parameter = signature
        .params
        .iter()
        .filter_map(|param| param.name.as_deref())
        .any(|name| {
            word_offsets(&state, name)
                .into_iter()
                .any(|at| !state[..at].ends_with(['.', ':']))
        });
    if reads_parameter {
        return None;
    }
    // Only a receiver path (`self.len`) is respelled; `self::MAX` names the
    // module and stays as written.
    let receiver_reads = word_offsets(&state, "self")
        .into_iter()
        .filter(|&at| {
            !state[..at].ends_with(['.', ':']) && state[at + "self".len()..].starts_with('.')
        })
        .collect::<Vec<_>>();
    if receiver_reads.is_empty() {
        return None;
    }
    let mut respelled = state.clone();
    for at in receiver_reads.into_iter().rev() {
        respelled.replace_range(at..at + "self".len(), subject);
    }
    Some(format!("`{respelled}`{rest}"))
}

/// Byte offsets where `word` occurs in `text` as a whole identifier (the
/// boundary rule of [`replace_word`]).
fn word_offsets(text: &str, word: &str) -> Vec<usize> {
    if word.is_empty() {
        return Vec::new();
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| {
            !text[..at].chars().next_back().is_some_and(ident)
                && !text[at + word.len()..].chars().next().is_some_and(ident)
        })
        .collect()
}

/// #15281: the input condition that tells `a && b` from `a || b`. The two
/// agree when both operands are true or both are false, so inputs that
/// merely satisfy the changed predicate (`in_stock || paid` with both true)
/// pass under either; the discriminating inputs make exactly one true.
fn logical_split(seam: &RepoSeam) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let logical = single_logical(seam.expression())?;
    let neighbor = if logical.op == "&&" { "||" } else { "&&" };
    Some(format!(
        "exactly one of `{}` and `{}` is true (where `{}` and `{neighbor}` differ)",
        one_line(logical.lhs.trim()),
        one_line(logical.rhs.trim()),
        logical.op
    ))
}

/// #22540: the inputs a longer chain (`a || b || c`, `a || b && c`) needs.
/// Which part changed is not in the seam, but inputs that merely satisfy the
/// whole chain can do so through another part, and then the test does not
/// notice the change. The parts are those of the outermost connective.
fn logical_chain(seam: &RepoSeam) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let op = logical_chain_op(seam.expression())?;
    let (others, hiding) = if op == "||" {
        ("false", "true")
    } else {
        ("true", "false")
    };
    Some(format!(
        "only the changed part of the `{op}` condition decides: every other part is {others} (a {hiding} one hides the change)"
    ))
}

/// `rendered` as an earlier ripr wrote it, when its prompts named the whole
/// chain instead of the part that decides.
fn whole_chain_prompt(seam: &RepoSeam, rendered: &str) -> Option<String> {
    let RequiredDiscriminator::BoundaryValue { description } = seam.required_discriminator() else {
        return None;
    };
    let now = escape(&logical_chain(seam)?);
    let whole = description.split_whitespace().collect::<Vec<_>>().join(" ");
    rendered
        .contains(&now)
        .then(|| rendered.replace(&now, &escape(&whole)))
}

/// " for `a`, `b` and `c`": the inputs a return-value test chooses, or
/// nothing when it chooses none.
fn chosen_inputs_text(inputs: &[String]) -> String {
    match inputs {
        [] => String::new(),
        [only] => format!(" for `{only}`"),
        [rest @ .., last] => format!(
            " for {} and `{last}`",
            rest.iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// What earlier versions ended a predicate-boundary prompt with. A stub
/// written with one of them is the same test, so `--write` keeps it instead
/// of adding a `_2` beside it.
const PREVIOUS_PREDICATE_CHANGE_HINTS: [&str; 2] = [
    " before the predicate change",
    " after the predicate change (what the changed code returns now)",
];

/// The value contract a predicate-boundary prompt ends with.
const PREDICATE_CHANGE_HINT: &str = " after the predicate change (what the change is meant to return; report a mismatch instead of asserting it)";

/// A predicate change alters which branch the written inputs reach, so the
/// label names which side to pin: what the change is meant to return, the
/// same rule as the repair card and the `ripr init --agents` block (#17726).
/// Either side discriminates the change at the boundary input, and only the
/// current value passes against the working tree the loop verifies. The
/// change itself may be the bug (#20247), so the label never asks for
/// whatever the code returns: where the code returns something else, the
/// label says to report it instead of asserting it.
fn after_predicate_change(seam: &RepoSeam, hint: String) -> String {
    if seam.kind() == SeamKind::PredicateBoundary {
        format!("{hint}{PREDICATE_CHANGE_HINT}")
    } else {
        hint
    }
}

/// The tail of a "write the value `owner` should return" fill-in. A boundary
/// names the condition that tells the change apart (`when total == 100`). A
/// changed return value only names the changed code, so the tail names the
/// inputs the test chooses and quotes the change after them: "should return
/// when 43" or "should return when self.items.sum() >= self.limit" does not
/// read as a sentence and suggests a condition the change does not state.
fn discriminator_hint(seam: &RepoSeam, inputs: &[String], condition: Option<&Condition>) -> String {
    match seam.required_discriminator() {
        RequiredDiscriminator::BoundaryValue { description } if !description.trim().is_empty() => {
            match boundary_condition(seam, condition) {
                Some(boundary) => format!(" when {boundary}"),
                None => format!(" when {}", one_line(description)),
            }
        }
        RequiredDiscriminator::ReturnValue { description } if !description.trim().is_empty() => {
            format!(
                "{} (the changed code is `{}`)",
                chosen_inputs_text(inputs),
                one_line(description)
            )
        }
        RequiredDiscriminator::MatchArmTaken { arm } if !arm.trim().is_empty() => {
            format!(" when the `{}` arm runs", one_line(arm))
        }
        RequiredDiscriminator::FieldValue { field } if !field.trim().is_empty() => {
            format!(", including its field `{}`", one_line(field))
        }
        _ => format!(" for these inputs (`{}`)", one_line(seam.expression())),
    }
}

/// A `&mut Formatter` parameter, by any of the spellings the owner file can
/// use for `std::fmt::Formatter`. A reference lifetime and the formatter's
/// own lifetime argument are ignored, and so is a leading `::`. The match is
/// by spelling: a file's own type named `Formatter` is refused too, which
/// withholds a stub and never offers a wrong one.
fn is_formatter_parameter(ty: &str) -> bool {
    // The type is read as written: `&mut` may be followed by a newline and a
    // path may space its `::` (`std :: fmt :: Formatter`), so collapse
    // whitespace before the reference and drop it inside the path.
    let ty = ty.split_whitespace().collect::<Vec<_>>().join(" ");
    strip_mut_reference(&ty).is_some_and(|inner| {
        let inner: String = inner.split_whitespace().collect();
        let path = strip_generic_arguments(&inner);
        matches!(
            path.strip_prefix("::").unwrap_or(path),
            "Formatter"
                | "fmt::Formatter"
                | "std::fmt::Formatter"
                | "core::fmt::Formatter"
                | "alloc::fmt::Formatter"
        )
    })
}

/// The format spec (`""` for `Display`, `":?"` for `Debug`, ...) when the
/// owner is the `fmt` method of a `std::fmt` formatting trait: `&self`, one
/// `&mut Formatter` parameter, returning `fmt::Result`. A bare trait name
/// (`impl Display for T`) counts only when the file neither declares a trait
/// of that name nor imports it from outside `std::fmt`/`core::fmt`.
fn format_trait_spec(
    signature: &OwnerSignature,
    owner_trait: Option<&str>,
    return_type: &str,
    source: &str,
    offset: usize,
) -> Option<&'static str> {
    if signature.name != "fmt" || signature.receiver != Some(OwnerReceiver::Ref) {
        return None;
    }
    let [param] = signature.params.as_slice() else {
        return None;
    };
    let formatter = strip_generic_arguments(strip_mut_reference(&param.ty)?);
    if !matches!(
        formatter,
        "Formatter" | "fmt::Formatter" | "std::fmt::Formatter" | "core::fmt::Formatter"
    ) || !matches!(
        return_type.trim(),
        "Result" | "fmt::Result" | "std::fmt::Result" | "core::fmt::Result"
    ) {
        return None;
    }
    let trait_path = strip_generic_arguments(owner_trait?);
    let trait_name = ["std::fmt::", "core::fmt::", "fmt::"]
        .iter()
        .find_map(|prefix| trait_path.strip_prefix(prefix))
        .unwrap_or(trait_path);
    let spec = match trait_name {
        "Display" => "",
        "Debug" => ":?",
        "LowerHex" => ":x",
        "UpperHex" => ":X",
        "Octal" => ":o",
        "Binary" => ":b",
        "LowerExp" => ":e",
        "UpperExp" => ":E",
        "Pointer" => ":p",
        _ => return None,
    };
    // A file that does not parse cleanly fails closed, and so does one that
    // rebinds `std`, `core` or `alloc` (`mod std`, `use mine as core`).
    let parse = parse_clean_source_file(source)?;
    let root = parse.tree();
    if !std_roots_are_real_in(&root, &roots_reached(&root, trait_path, trait_name)) {
        return None;
    }
    // Only the imports of the module that holds the impl can bind a name in
    // its header; one in a sibling module does not.
    let scope = impl_scope_uses(&root, offset)?;
    let names_std_trait = match trait_path.strip_prefix("fmt::") {
        // `fmt::Display` is the std trait only when `fmt` is the std module.
        Some(_) => fmt_module_is_std_in(&root) && scope_imports_std_fmt(&scope),
        None if trait_name == trait_path => bare_name_is_std_fmt_trait(&root, &scope, trait_name),
        None => true,
    };
    names_std_trait.then_some(spec)
}

const STD_ROOTS: [&str; 3] = ["std", "core", "alloc"];

/// The crate roots (`std`, `core`, `alloc`) the impl's trait is reached
/// through: the trait path's own first segment, or, for a `fmt::` or bare
/// path, the first segment of each import that binds `fmt` or the name.
fn roots_reached(root: &ast::SourceFile, trait_path: &str, trait_name: &str) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    let mut add = |path: &str| {
        let first = path.split("::").next().unwrap_or_default();
        if STD_ROOTS.contains(&first) && !roots.iter().any(|seen| seen == first) {
            roots.push(first.to_string());
        }
    };
    // A path that already starts at a root (`std::fmt::Display`) does not
    // resolve through any import.
    let first = trait_path.split("::").next().unwrap_or_default();
    if STD_ROOTS.contains(&first) {
        return vec![first.to_string()];
    }
    for tree in root
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
    {
        let full = full_use_path(&tree);
        let full = full.strip_suffix("::self").unwrap_or(&full).to_string();
        let bound = match tree.rename().and_then(|rename| rename.name()) {
            Some(alias) => alias.text().to_string(),
            None => full.rsplit("::").next().unwrap_or_default().to_string(),
        };
        if bound == "fmt" || bound == trait_name {
            add(&full);
        }
    }
    roots
}

/// Whether each of `roots` names the real crate in this file: no `mod std`,
/// no `extern crate other as core`, and no `use` that binds the name to
/// another path. A root the impl does not reach is not checked, so a
/// crate's own `mod core` does not refuse `impl fmt::Display`.
fn std_roots_are_real_in(root: &ast::SourceFile, roots: &[String]) -> bool {
    let checked = |name: &str| roots.iter().any(|reached| reached == name);
    let declares = root
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.name().is_some_and(|n| checked(n.text())));
    let renamed_crate = root
        .syntax()
        .descendants()
        .filter_map(ast::ExternCrate::cast)
        .any(|krate| {
            let alias = krate
                .rename()
                .and_then(|rename| rename.name())
                .map(|alias| alias.text().to_string());
            let crate_name = krate.name_ref().map(|name| name.text().to_string());
            alias.is_some_and(|alias| checked(&alias) && Some(&alias) != crate_name.as_ref())
        });
    let rebound_by_use = root
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
        .any(|tree| {
            let full = full_use_path(&tree);
            let full = full.strip_suffix("::self").unwrap_or(&full).to_string();
            let bound = match tree.rename().and_then(|rename| rename.name()) {
                Some(alias) => alias.text().to_string(),
                None => full.rsplit("::").next().unwrap_or_default().to_string(),
            };
            checked(&bound) && full != bound
        });
    !declares && !renamed_crate && !rebound_by_use
}

/// Whether a bare `name` in an impl header can be the `std::fmt` trait: the
/// file declares no `trait name`, any `fmt` it names is the std module, and
/// the impl's own module imports `name`, every such import being that same
/// trait from `std::fmt`, `core::fmt`, `alloc::fmt` or a std `fmt`. With no
/// such import the name is unresolved (a glob such as `use custom::*` or a
/// parent module may supply a user trait), so it does not count.
fn bare_name_is_std_fmt_trait(root: &ast::SourceFile, scope: &[ast::UseTree], name: &str) -> bool {
    let declares = root
        .syntax()
        .descendants()
        .filter_map(ast::Trait::cast)
        .any(|declared| declared.name().is_some_and(|n| n.text() == name));
    if declares || !fmt_module_is_std_in(root) {
        return false;
    }
    let imports: Vec<String> = scope
        .iter()
        .map(use_binding)
        .filter(|(_, bound)| bound == name)
        .map(|(full, _)| full)
        .collect();
    // `use std::fmt::Debug as Display` binds `Display` to `Debug`: the spec
    // is chosen from the bound name, so only an import of that same trait
    // counts.
    !imports.is_empty()
        && imports.iter().all(|full| {
            ["std::fmt::", "core::fmt::", "alloc::fmt::"]
                .iter()
                .any(|prefix| full.strip_prefix(prefix) == Some(name))
                || (full.strip_prefix("fmt::") == Some(name) && scope_imports_std_fmt(scope))
        })
}

/// Whether the impl's module imports `fmt`, and only as `std::fmt`,
/// `core::fmt` or `alloc::fmt`. Without such an import `fmt` may come from a
/// glob or a parent module, so it does not count.
fn scope_imports_std_fmt(scope: &[ast::UseTree]) -> bool {
    let imports: Vec<String> = scope
        .iter()
        .map(use_binding)
        .filter(|(_, bound)| bound == "fmt")
        .map(|(full, _)| full)
        .collect();
    !imports.is_empty()
        && imports
            .iter()
            .all(|full| matches!(full.as_str(), "std::fmt" | "core::fmt" | "alloc::fmt"))
}

/// The leaf `use` trees declared directly in the module that holds the impl
/// at `offset` (the file root for a top-level impl): the imports that can
/// bind a name in that impl's header. `None` when no impl holds `offset` or
/// any of those imports is cfg-gated.
fn impl_scope_uses(root: &ast::SourceFile, offset: usize) -> Option<Vec<ast::UseTree>> {
    use ra_ap_syntax::ast::HasModuleItem;
    let offset = ra_ap_syntax::TextSize::try_from(offset).ok()?;
    let owner = root
        .syntax()
        .descendants()
        .filter_map(ast::Impl::cast)
        .filter(|item| item.syntax().text_range().contains_inclusive(offset))
        .min_by_key(|item| item.syntax().text_range().len())?;
    let items: Vec<ast::Item> = match owner.syntax().ancestors().find_map(ast::Module::cast) {
        Some(module) => module.item_list()?.items().collect(),
        None => root.items().collect(),
    };
    let imports: Vec<ast::Use> = items
        .into_iter()
        .filter_map(|item| match item {
            ast::Item::Use(import) => Some(import),
            _ => None,
        })
        .collect();
    // A cfg-gated import binds its name only in some builds, and which one a
    // plain `cargo test` sees is not known here: refuse rather than guess.
    if imports.iter().any(has_cfg_gate) {
        return None;
    }
    Some(
        imports
            .into_iter()
            .filter_map(|import| import.use_tree())
            .flat_map(|tree| {
                tree.syntax()
                    .descendants()
                    .filter_map(ast::UseTree::cast)
                    .collect::<Vec<_>>()
            })
            .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
            .collect(),
    )
}

/// The full imported path (without a trailing `::self`) and the name a leaf
/// `use` tree binds.
fn use_binding(tree: &ast::UseTree) -> (String, String) {
    let full = full_use_path(tree);
    let full = full.strip_suffix("::self").unwrap_or(&full).to_string();
    let bound = match tree.rename().and_then(|rename| rename.name()) {
        Some(alias) => alias.text().to_string(),
        None => full.rsplit("::").next().unwrap_or_default().to_string(),
    };
    (full, bound)
}

/// Whether a `fmt` path segment in this file can be the `std::fmt` module:
/// the file declares no `mod fmt` or `extern crate .. as fmt`, and a `use`
/// binds `fmt` (directly or renamed) only from `std::fmt`, `core::fmt` or
/// `alloc::fmt`.
fn fmt_module_is_std_in(root: &ast::SourceFile) -> bool {
    let declares = root
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.name().is_some_and(|n| n.text() == "fmt"));
    // `extern crate fmt;` or `extern crate other as fmt;` names a crate.
    let extern_fmt = root
        .syntax()
        .descendants()
        .filter_map(ast::ExternCrate::cast)
        .any(|krate| {
            let bound = match krate.rename().and_then(|rename| rename.name()) {
                Some(alias) => alias.text().to_string(),
                None => krate
                    .name_ref()
                    .map(|name| name.text().to_string())
                    .unwrap_or_default(),
            };
            bound == "fmt"
        });
    if declares || extern_fmt {
        return false;
    }
    root.syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
        .filter_map(|tree| {
            // `use std::fmt::{self}` binds `fmt` through `self`.
            let full = full_use_path(&tree);
            let full = full.strip_suffix("::self").unwrap_or(&full).to_string();
            let bound = match tree.rename().and_then(|rename| rename.name()) {
                Some(alias) => alias.text().to_string(),
                None => full.rsplit("::").next().unwrap_or_default().to_string(),
            };
            (bound == "fmt").then_some(full)
        })
        .all(|full| matches!(full.as_str(), "std::fmt" | "core::fmt" | "alloc::fmt"))
}

/// The full imported path of a leaf `use` tree, from the outermost tree
/// inward, without whitespace or a leading `::`.
fn full_use_path(tree: &ast::UseTree) -> String {
    let mut segments: Vec<String> = tree
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|ancestor| ancestor.path())
        .map(|path| path.syntax().text().to_string())
        .collect();
    segments.reverse();
    let full: String = segments
        .join("::")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    full.trim_start_matches("::").to_string()
}

/// The ending of a generated test name for a probe kind. The one table:
/// `ripr agent stub` and the repair packet's `recommended_test.name` both
/// read it, so the two cannot name the same gap differently (#19136).
pub(crate) fn name_suffix(kind: SeamKind) -> &'static str {
    match kind {
        SeamKind::PredicateBoundary => "boundary_test",
        SeamKind::ErrorVariant => "exact_error_variant",
        SeamKind::ReturnValue => "return_value_test",
        SeamKind::FieldConstruction => "field_test",
        SeamKind::SideEffect => "side_effect_observer",
        SeamKind::MatchArm => "match_arm_test",
        SeamKind::CallPresence => "call_presence_observer",
    }
}

/// The first free spelling of `base` in the uniqueness scope: `base`, then
/// `base_2`, `base_3`, ... Parser-backed (#8990 review X2): a `fn` spelled
/// inside a block comment or a string literal is not a test and does not
/// occupy the name. Scopes that do not parse cleanly keep the previous
/// lexical search, which errs toward suffixing rather than shadowing.
fn unique_test_name(base: &str, scope: &StubScope<'_>) -> String {
    let taken = |name: &str| scope_contains_fn_named(scope, name);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| base.to_string())
}

/// Whether an actual `fn` item named `name` sits in the uniqueness scope.
/// Falls back to the raw-text search when the scope does not parse cleanly.
fn scope_contains_fn_named(scope: &StubScope<'_>, name: &str) -> bool {
    if let Some(parse) = parse_clean_source_file(scope.parse_unit) {
        return parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .any(|function| {
                let range = function.syntax().text_range();
                function.name().is_some_and(|n| n.text() == name)
                    && usize::from(range.start()) >= scope.range.start
                    && usize::from(range.end()) <= scope.range.end
            });
    }
    let scope_source = scope.text();
    scope_source
        .match_indices(&format!("fn {name}"))
        .any(|(index, matched)| {
            scope_source[index + matched.len()..]
                .chars()
                .next()
                .is_some_and(|c| c == '(' || c == '<' || c.is_whitespace())
        })
}

pub(crate) fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (index, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if index > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        }
    }
    out
}

fn line_indent(source: &str, offset: usize) -> String {
    let line_start = source
        .get(..offset)
        .and_then(|prefix| prefix.rfind('\n').map(|index| index + 1))
        .unwrap_or(0);
    source
        .get(line_start..)
        .unwrap_or_default()
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// `text` on one line, without its comments: joined into a line, a `//`
/// comment reads as code and hides what follows it (#22540).
fn one_line(text: &str) -> String {
    let code = without_comments(text);
    code.as_deref()
        .unwrap_or(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` without its comments, or `None` when it has none or is no
/// expression. The parser decides: `"https://x"` holds no comment.
fn without_comments(text: &str) -> Option<String> {
    if !text.contains("//") && !text.contains("/*") {
        return None;
    }
    if let Some(condition) = text.trim_start().strip_prefix("if ") {
        return without_comments(condition).map(|code| format!("if {code}"));
    }
    let expression = parse_clean_expression(text.trim())?;
    Some(
        expression
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .map(|token| match token.kind() {
                SyntaxKind::COMMENT => " ".to_string(),
                _ => token.text().to_string(),
            })
            .collect(),
    )
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('{', "{{")
        .replace('}', "}}")
}

mod beside;
mod boundary_reads;
mod error_payload;
mod expected_value;
use expected_value::{Replaced, Siblings, expected_value, logical_extent, siblings};
pub(in crate::analysis) use expected_value::{TEXT_METHODS, condition_value_with_text_methods};
mod format_alignment;
mod length_inputs;
pub(in crate::analysis) mod match_inputs;
mod old_condition;
pub(crate) use old_condition::{ConditionChange, OldSide, old_side};
mod receiver;
mod reused_inputs;
mod separating;
use separating::{Condition, Separation};
pub(crate) use separating::{is_condition, was_scope};

#[cfg(test)]
mod old_condition_tests;
#[cfg(test)]
mod separating_tests;
#[cfg(test)]
mod tests;

/// The package's effective edition year: its own `edition`, or the workspace
/// root's `[workspace.package] edition` for `edition.workspace = true`, or 2015
/// when absent. `None` when it cannot be resolved.
pub(crate) fn package_edition(root: &Path, manifest: &Path, package: &toml::Table) -> Option<u32> {
    let parse = |value: &toml::Value| value.as_str()?.trim().parse::<u32>().ok();
    match package.get("edition") {
        None => Some(2015),
        Some(value @ toml::Value::String(_)) => parse(value),
        Some(toml::Value::Table(table)) if table.get("workspace")?.as_bool()? => {
            let start = manifest.parent().unwrap_or(Path::new(""));
            super::workspace::inherited_workspace_edition(start, package, |dir| {
                crate::bounded_input::read_metadata_toml(root.join(dir).join("Cargo.toml"))
                    .ok()?
                    .parse::<toml::Table>()
                    .ok()
            })
        }
        Some(_) => None,
    }
}

pub(crate) use super::workspace::normalize_components;
