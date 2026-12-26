//! Typed product-gate authority for ordinary PR qualification.
//!
//! This module deliberately does not execute gates or select runners. It owns
//! the proposition, applicability, and claim boundary so those meanings can
//! later be consumed by several routes without deriving product truth from
//! workflow YAML.

#![allow(
    dead_code,
    reason = "canonical authority is introduced before workflow consumers migrate"
)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub mod qualification;

/// The selected #3825 runner contract. Nextest owns compiled lib, bin,
/// integration, and example test binaries; Cargo and rustdoc own doctests,
/// which nextest cannot execute. Both rows are required, both run with default
/// features, and neither stands in for the separate Perl library tests.
pub const TEST_RUNNER_CONTRACT: &str = "canonical_nextest_plus_cargo_doc";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProductGateId {
    Formatting,
    AllFeaturesCheck,
    Clippy,
    WorkspaceTests,
    WorkspaceDocTests,
    Precommit,
    EvidencePromotionHonesty,
    AgentSkills,
    Dependencies,
    ProcessPolicy,
    NetworkPolicy,
    Goldens,
    Fixtures,
    // Additional hosted producers. The command parity view below deliberately
    // remains the focused rerun catalog, not the complete hosted portfolio.
    BasePreparation,
    BaseCompilerRecovery,
    BaseFormatRecovery,
    BaseUserText,
    CapabilityProducers,
    CapabilityDocs,
    VerdictCorpora,
    PrEvidence,
    SchemaSweep,
    WildcardRetention,
    WorkspacePreparation,
    RustOnlyClippy,
    PartitionOne,
    PartitionTwo,
    CoveredBy,
    PerlTests,
    BaseMerge,
    PrException,
    DocsPreflight,
    DocsInventory,
    DocsContracts,
    DocsPrecommit,
    DocsGuides,
    DocsCapabilities,
    EditorSetup,
    EditorCompile,
    EditorPackage,
    EditorE2e,
}

impl ProductGateId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Formatting => "product.rust.formatting",
            Self::AllFeaturesCheck => "product.rust.all_features_check",
            Self::Clippy => "product.rust.clippy",
            Self::WorkspaceTests => "product.rust.workspace_tests",
            Self::WorkspaceDocTests => "product.rust.workspace_doc_tests",
            Self::Precommit => "product.repository.precommit",
            Self::EvidencePromotionHonesty => "product.evidence.promotion_honesty",
            Self::AgentSkills => "product.repository.agent_skills",
            Self::Dependencies => "product.repository.dependencies",
            Self::ProcessPolicy => "product.repository.process_policy",
            Self::NetworkPolicy => "product.repository.network_policy",
            Self::Goldens => "product.evidence.goldens",
            Self::Fixtures => "product.evidence.fixtures",
            Self::BasePreparation => "product.policy.base_preparation",
            Self::BaseCompilerRecovery => "product.policy.base_compiler_recovery",
            Self::BaseFormatRecovery => "product.policy.base_format_recovery",
            Self::BaseUserText => "product.policy.base_user_text",
            Self::CapabilityProducers => "product.contract.capability_producers",
            Self::CapabilityDocs => "product.contract.capability_docs",
            Self::VerdictCorpora => "product.evidence.verdict_corpora",
            Self::PrEvidence => "product.evidence.pr",
            Self::SchemaSweep => "product.contract.schema_sweep",
            Self::WildcardRetention => "product.evidence.wildcard_retention",
            Self::WorkspacePreparation => "product.rust.workspace_preparation",
            Self::RustOnlyClippy => "product.rust.rust_only_clippy",
            Self::PartitionOne => "product.rust.partition_1",
            Self::PartitionTwo => "product.rust.partition_2",
            Self::CoveredBy => "product.repository.covered_by",
            Self::PerlTests => "product.rust.lang_perl",
            Self::BaseMerge => "product.repository.base_merge",
            Self::PrException => "product.evidence.pr_exception",
            Self::DocsPreflight => "product.docs.preflight",
            Self::DocsInventory => "product.docs.inventory",
            Self::DocsContracts => "product.docs.markdown_contracts",
            Self::DocsPrecommit => "product.docs.precommit",
            Self::DocsGuides => "product.docs.guide_contracts",
            Self::DocsCapabilities => "product.docs.capabilities",
            Self::EditorSetup => "product.editor.setup",
            Self::EditorCompile => "product.editor.compile",
            Self::EditorPackage => "product.editor.package",
            Self::EditorE2e => "product.editor.e2e",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProductSurface {
    Rust,
    RepositoryPolicy,
    Evidence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ProductGateRole {
    Required,
    Advisory,
    Scheduled,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ProductGateSelection {
    Selected,
    NoOp,
    Quarantined,
    NotProven,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ProductGateTrustClass {
    Repository,
    ExternalTree,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductGateDefinition {
    pub id: ProductGateId,
    pub role: ProductGateRole,
    pub surfaces: BTreeSet<ProductSurface>,
    pub command: &'static str,
    pub claim: &'static str,
    pub non_claim: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductGateRow {
    pub definition: ProductGateDefinition,
    pub selection: ProductGateSelection,
    pub reason: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductGateSubject {
    pub changed_surfaces: BTreeSet<ProductSurface>,
    pub selectors_authoritative: bool,
    pub trust_class: ProductGateTrustClass,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductGatePlan {
    pub rows: Vec<ProductGateRow>,
    pub full_route_reason: Option<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductGateParity {
    pub aligned: bool,
    pub plan_gate_ids: BTreeSet<&'static str>,
    pub producer_gate_ids: BTreeSet<&'static str>,
    pub missing_from_producer: BTreeSet<&'static str>,
    pub unrepresented_producer_gates: BTreeSet<&'static str>,
}

impl ProductGateParity {
    pub fn compare(producer_gate_ids: BTreeSet<ProductGateId>) -> Self {
        let plan_gate_ids: BTreeSet<_> = product_gate_definitions()
            .into_iter()
            .map(|gate| gate.id.as_str())
            .collect();
        let producer_gate_ids: BTreeSet<_> = producer_gate_ids
            .into_iter()
            .map(ProductGateId::as_str)
            .collect();
        let missing_from_producer: BTreeSet<&'static str> = plan_gate_ids
            .difference(&producer_gate_ids)
            .copied()
            .collect();
        let unrepresented_producer_gates: BTreeSet<&'static str> = producer_gate_ids
            .difference(&plan_gate_ids)
            .copied()
            .collect();

        Self {
            aligned: missing_from_producer.is_empty() && unrepresented_producer_gates.is_empty(),
            plan_gate_ids,
            producer_gate_ids,
            missing_from_producer,
            unrepresented_producer_gates,
        }
    }
}

impl ProductGatePlan {
    pub fn for_subject(subject: &ProductGateSubject) -> Self {
        let definitions = product_gate_definitions();
        let full_route_reason = if !subject.selectors_authoritative {
            Some("selector authority is missing; the complete product route is required")
        } else if subject.trust_class == ProductGateTrustClass::ExternalTree {
            Some(
                "external-tree applicability is not yet demonstrated; the complete product route is required",
            )
        } else {
            None
        };

        let rows = definitions
            .into_iter()
            .map(|definition| {
                let selection = if full_route_reason.is_some()
                    || definition
                        .surfaces
                        .iter()
                        .any(|surface| subject.changed_surfaces.contains(surface))
                {
                    ProductGateSelection::Selected
                } else {
                    ProductGateSelection::NoOp
                };
                ProductGateRow {
                    definition,
                    selection,
                    reason: if selection == ProductGateSelection::Selected {
                        full_route_reason.unwrap_or("changed surface is applicable")
                    } else {
                        "no changed surface is applicable"
                    },
                }
            })
            .collect();

        Self {
            rows,
            full_route_reason,
        }
    }
}

pub fn product_gate_definitions() -> Vec<ProductGateDefinition> {
    let mut rust = BTreeSet::new();
    rust.insert(ProductSurface::Rust);
    let mut policy = BTreeSet::new();
    policy.insert(ProductSurface::RepositoryPolicy);
    let mut evidence = BTreeSet::new();
    evidence.insert(ProductSurface::Evidence);

    vec![
        gate(
            ProductGateId::Formatting,
            ProductGateRole::Required,
            rust.clone(),
            "cargo fmt --check",
            "formatting is accepted as repository product input",
            "does not prove runtime behavior",
        ),
        gate(
            ProductGateId::AllFeaturesCheck,
            ProductGateRole::Required,
            rust.clone(),
            "cargo clippy -p ripr --all-targets --all-features -- -D warnings",
            "all-feature ripr targets, including tests, type-check and satisfy the configured lint contract",
            "does not execute feature-gated tests or check every feature combination",
        ),
        gate(
            ProductGateId::Clippy,
            ProductGateRole::Required,
            rust.clone(),
            "cargo clippy --workspace --all-targets -- -D warnings",
            "the workspace type-checks (the same unit set `cargo check --workspace --all-targets` builds) and the configured lint contract holds",
            "does not prove runtime behavior or tests observing changed behavior",
        ),
        gate(
            ProductGateId::WorkspaceTests,
            ProductGateRole::Required,
            rust.clone(),
            "cargo nextest run --workspace --profile ci",
            "the default-feature workspace test binaries selected by nextest's unfiltered `ci` profile pass, and a fresh JUnit report names at least one of them",
            "does not execute Rust doctests or non-default-feature tests such as `lang-perl`, and does not prove mutation resistance",
        ),
        gate(
            ProductGateId::WorkspaceDocTests,
            ProductGateRole::Required,
            rust.clone(),
            "cargo test --workspace --doc",
            "the default-feature workspace Rust doctests compile and pass under Cargo and rustdoc",
            "does not replace nextest coverage of compiled test binaries",
        ),
        gate(
            ProductGateId::Precommit,
            ProductGateRole::Required,
            policy.clone(),
            "cargo xtask ci-policy",
            "repository policy, complete change-set and whitespace invariants hold; selected Clippy remains owned by the explicit workspace lint producer",
            "does not replace product tests",
        ),
        gate(
            ProductGateId::EvidencePromotionHonesty,
            ProductGateRole::Required,
            evidence.clone(),
            "cargo xtask check-evidence-promotion-honesty",
            "evidence promotion claims obey their contract",
            "does not establish the underlying evidence itself",
        ),
        gate(
            ProductGateId::AgentSkills,
            ProductGateRole::Required,
            policy.clone(),
            "cargo policy preflight",
            "workflow policy and checked-in agent skills obey repository policy before the product build",
            "does not validate provider execution",
        ),
        gate(
            ProductGateId::Dependencies,
            ProductGateRole::Required,
            policy.clone(),
            "cargo xtask check-dependencies",
            "dependency policy holds",
            "does not prove dependency behavior",
        ),
        gate(
            ProductGateId::ProcessPolicy,
            ProductGateRole::Required,
            policy.clone(),
            "cargo xtask check-process-policy",
            "process policy holds",
            "does not authorize arbitrary processes",
        ),
        gate(
            ProductGateId::NetworkPolicy,
            ProductGateRole::Required,
            policy.clone(),
            "cargo xtask check-network-policy",
            "network policy holds",
            "does not prove network availability",
        ),
        gate(
            ProductGateId::Goldens,
            ProductGateRole::Required,
            evidence.clone(),
            "cargo xtask goldens check",
            "golden output contracts hold",
            "does not prove unrepresented behavior",
        ),
        gate(
            ProductGateId::Fixtures,
            ProductGateRole::Required,
            evidence,
            "cargo xtask fixtures",
            "fixture contracts hold",
            "does not prove live-repository behavior",
        ),
    ]
}

fn gate(
    id: ProductGateId,
    role: ProductGateRole,
    surfaces: BTreeSet<ProductSurface>,
    command: &'static str,
    claim: &'static str,
    non_claim: &'static str,
) -> ProductGateDefinition {
    ProductGateDefinition {
        id,
        role,
        surfaces,
        command,
        claim,
        non_claim,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject(surface: ProductSurface) -> ProductGateSubject {
        ProductGateSubject {
            changed_surfaces: [surface].into_iter().collect(),
            selectors_authoritative: true,
            trust_class: ProductGateTrustClass::Repository,
        }
    }

    #[test]
    fn rust_changes_select_rust_gates_and_no_op_policy_gates() {
        let plan = ProductGatePlan::for_subject(&subject(ProductSurface::Rust));

        assert!(plan.full_route_reason.is_none());
        assert!(plan.rows.iter().any(|row| {
            row.definition.id == ProductGateId::WorkspaceTests
                && row.selection == ProductGateSelection::Selected
        }));
        assert!(plan.rows.iter().any(|row| {
            row.definition.id == ProductGateId::WorkspaceDocTests
                && row.selection == ProductGateSelection::Selected
        }));
        assert!(plan.rows.iter().any(|row| {
            row.definition.id == ProductGateId::Dependencies
                && row.selection == ProductGateSelection::NoOp
        }));
    }

    #[test]
    fn workspace_test_roles_keep_nextest_and_doctests_distinct() {
        let definitions = product_gate_definitions();

        assert_eq!(TEST_RUNNER_CONTRACT, "canonical_nextest_plus_cargo_doc");
        assert!(definitions.iter().any(|gate| {
            gate.id == ProductGateId::WorkspaceTests
                && gate.command == "cargo nextest run --workspace --profile ci"
                && gate.non_claim.contains("does not execute Rust doctests")
                && gate.non_claim.contains("non-default-feature tests")
        }));
        assert!(definitions.iter().any(|gate| {
            gate.id == ProductGateId::WorkspaceDocTests
                && gate.command == "cargo test --workspace --doc"
                && gate.non_claim.contains("does not replace nextest coverage")
        }));
    }

    #[test]
    fn missing_selector_authority_selects_every_gate() {
        let mut subject = subject(ProductSurface::Rust);
        subject.selectors_authoritative = false;
        let plan = ProductGatePlan::for_subject(&subject);

        assert!(plan.full_route_reason.is_some());
        assert!(
            plan.rows
                .iter()
                .all(|row| row.selection == ProductGateSelection::Selected)
        );
    }

    #[test]
    fn external_tree_is_not_silently_scoped() {
        let mut subject = subject(ProductSurface::Evidence);
        subject.trust_class = ProductGateTrustClass::ExternalTree;
        let plan = ProductGatePlan::for_subject(&subject);

        assert_eq!(
            plan.full_route_reason,
            Some(
                "external-tree applicability is not yet demonstrated; the complete product route is required",
            )
        );
        assert!(
            plan.rows
                .iter()
                .all(|row| row.selection == ProductGateSelection::Selected)
        );
    }

    #[test]
    fn definitions_have_unique_stable_ids_and_commands() {
        let definitions = product_gate_definitions();
        let ids: BTreeSet<_> = definitions.iter().map(|gate| gate.id.as_str()).collect();
        let commands: BTreeSet<_> = definitions.iter().map(|gate| gate.command).collect();

        assert_eq!(ids.len(), definitions.len());
        assert_eq!(commands.len(), definitions.len());
        assert!(
            definitions
                .iter()
                .all(|gate| gate.role == ProductGateRole::Required)
        );
    }

    #[test]
    fn current_required_gate_inventory_is_aligned() {
        let producer_ids: BTreeSet<_> = product_gate_definitions()
            .into_iter()
            .map(|gate| gate.id)
            .collect();

        assert!(ProductGateParity::compare(producer_ids).aligned);
    }

    #[test]
    fn parity_exposes_unrepresented_required_producer() {
        let producer_ids = [ProductGateId::Formatting]
            .into_iter()
            .collect::<BTreeSet<_>>();
        let parity = ProductGateParity::compare(producer_ids);

        assert!(!parity.aligned);
        assert!(
            parity
                .missing_from_producer
                .contains(ProductGateId::WorkspaceTests.as_str())
        );
    }
}
