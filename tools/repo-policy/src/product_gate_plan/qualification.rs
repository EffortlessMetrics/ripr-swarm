//! Product-independent allocation for the hosted qualification. A row means
//! work expected from the named producer, never a report that work ran.
use super::{
    ProductGateId, ProductGatePlan, ProductGateSelection, ProductGateSubject,
    ProductGateTrustClass, ProductSurface,
};
use crate::qualification_scope::Scope;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

mod command;
pub use command::command;
#[cfg(test)]
mod tests;

const GATES: &str = "rust-github";
const TESTS: &str = "rust-github-tests";
const DOCS: &str = "docs-gate";
const EDITOR: &str = "vscode-e2e";
const WORKSPACE_TESTS: &str = "workspace.test.default.nextest-ci";

#[derive(Debug, Serialize)]
struct Selection {
    rust: bool,
    docs_only: bool,
    vscode: bool,
    docs_markdown: bool,
    docs_capability: bool,
}

#[derive(Debug, Serialize)]
struct Obligation {
    id: &'static str,
    producer: &'static str,
    domain: &'static str,
    dependencies: Vec<&'static str>,
    disposition: &'static str,
    reason: &'static str,
    result_key: String,
}

#[derive(Debug, Serialize)]
struct Portfolio {
    selection: Selection,
    expected_results: BTreeMap<&'static str, &'static str>,
    obligations: Vec<Obligation>,
}

fn extension(path: &str) -> bool {
    path.starts_with("editors/vscode/")
        || matches!(
            path,
            ".github/workflows/ci.yml"
                | ".github/workflows/vscode-e2e.yml"
                | ".github/workflows/routed-rust.yml"
        )
}

// Only the established docs portfolio can replace the general Rust portfolio.
// A fixture, runtime resource or selector does not become prose via an .md
// suffix, and removing or renaming a non-docs path still selects that owner.
fn docs(path: &str) -> bool {
    if matches!(
        path,
        "CHANGELOG.md" | "docs/OUTPUT_SCHEMA.md" | "docs/ci/PRODUCT_GATE_PLAN.md"
    ) || path.starts_with("docs/agent-context/")
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return false;
    }
    if path.ends_with(".md") {
        return !path.contains('/')
            || path.starts_with("docs/")
            || path.starts_with("changelog.d/")
            || path.starts_with(".factory/skills/");
    }
    if !path.ends_with(".toml") || path.ends_with("/Cargo.toml") {
        return false;
    }
    path.starts_with("policy/doc-artifacts.d/")
        || path.starts_with(".ripr/traceability.d/")
        || path
            .strip_prefix("fixtures/")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(directory, rest)| {
                directory.ends_with("-verdict-corpus") && rest.starts_with("spec-scopes/")
            })
}

fn guides(path: &str) -> bool {
    matches!(
        path,
        "README.md" | "docs/how-to/first-rust-test.md" | "docs/ci/coverage.md"
    ) || (path.ends_with(".md")
        && (path.starts_with("docs/interop/")
            || path.starts_with("docs/status/")
            || path
                .strip_prefix("docs/")
                .is_some_and(|rest| !rest.contains('/'))))
}

fn registry(path: &str) -> bool {
    matches!(
        path,
        "docs/status/SUPPORT_TIERS.md" | "docs/LANGUAGE_ADAPTER_PREVIEW.md"
    ) || path.starts_with("docs/specs/")
}

struct Request<'a> {
    event: &'a str,
    reason: &'a str,
    labels: &'a BTreeSet<String>,
    scope: &'a Scope,
    pr_delta: Option<&'a crate::qualification_scope::Entry>,
    repeats_tree: bool,
    docs_eligible: bool,
    transaction: &'a str,
}

impl ProductGatePlan {
    fn qualification(request: Request<'_>) -> Result<Portfolio, String> {
        use ProductGateId::*;
        let Request {
            event,
            reason,
            labels,
            scope,
            pr_delta,
            repeats_tree,
            docs_eligible,
            transaction,
        } = request;
        let mut paths = scope.paths();
        if let Some(delta) = pr_delta {
            paths.extend(delta.changes.iter().map(|change| change.path.clone()));
        }
        let manual = event == "workflow_dispatch";
        let pr = event == "pull_request";
        let ordinary = reason == "candidate_current_unique_bounded";
        let complete = !repeats_tree
            && !scope.entries.is_empty()
            && pr_delta.is_none_or(|delta| !delta.changes.is_empty())
            && scope.entries.iter().all(|entry| !entry.changes.is_empty());
        // DocsGate requires the actual event base to be G's first parent.
        // Unknown, empty and exceptional subjects always take full proof.
        let docs_only = ordinary
            && complete
            && docs_eligible
            && paths.iter().all(|p| docs(p))
            && scope
                .entries
                .iter()
                .flat_map(|e| &e.changes)
                .all(|change| change.status != "T");
        let vscode = !manual
            && (!complete
                || labels.contains("full-ci")
                || labels.contains("vscode")
                || paths.iter().any(|p| extension(p)));
        let rust = !docs_only;
        let subject = ProductGateSubject {
            changed_surfaces: if rust {
                [
                    ProductSurface::Rust,
                    ProductSurface::Evidence,
                    ProductSurface::RepositoryPolicy,
                ]
                .into()
            } else {
                BTreeSet::new()
            },
            selectors_authoritative: complete,
            trust_class: ProductGateTrustClass::Repository,
        };
        let canonical = Self::for_subject(&subject);
        let mut obligations = Vec::new();
        let mut add = |id: ProductGateId, selected: bool, rationale| {
            let (producer, domain, dependencies) = id.producer();
            obligations.push(Obligation {
                id: id.as_str(),
                producer,
                domain,
                dependencies: dependencies.iter().map(|dep| dep.as_str()).collect(),
                disposition: if selected {
                    "execute"
                } else {
                    "not_applicable"
                },
                reason: if selected { "required" } else { rationale },
                result_key: format!("{transaction}/{producer}/{}", id.as_str()),
            });
        };
        for row in canonical.rows {
            let execute = match row.selection {
                ProductGateSelection::Selected if rust => true,
                ProductGateSelection::NoOp if docs_only => false,
                _ => {
                    return Err(format!(
                        "inconsistent canonical selection for {}",
                        row.definition.id.as_str()
                    ));
                }
            };
            add(row.definition.id, execute, "docs_only");
        }
        // Keep the staged DAG's stable IDs (#13514). Explicit command owners
        // below add to the rerun catalog instead of interpreting it as all CI.
        for id in [
            WorkspacePreparation,
            PartitionOne,
            PartitionTwo,
            CoveredBy,
            PerlTests,
            RustOnlyClippy,
            CapabilityProducers,
            CapabilityDocs,
            VerdictCorpora,
            SchemaSweep,
            WildcardRetention,
        ] {
            add(id, rust, "docs_only");
        }
        for id in [
            BasePreparation,
            BaseCompilerRecovery,
            BaseFormatRecovery,
            BaseUserText,
        ] {
            add(
                id,
                rust && !manual,
                if manual { "manual" } else { "docs_only" },
            );
        }
        add(
            BaseMerge,
            rust && pr,
            if pr { "docs_only" } else { "not_pull_request" },
        );
        add(
            PrEvidence,
            rust && ordinary,
            if docs_only {
                "docs_only"
            } else if manual {
                "manual"
            } else {
                "admitted_exception"
            },
        );
        add(PrException, !ordinary && !manual, "no_admitted_exception");
        for id in [DocsPreflight, DocsInventory, DocsContracts, DocsPrecommit] {
            add(id, docs_only, "full_rust");
        }
        add(
            DocsGuides,
            docs_only && paths.iter().any(|p| guides(p)),
            "outside_docs_guides",
        );
        add(
            DocsCapabilities,
            docs_only && paths.iter().any(|p| registry(p)),
            "outside_docs_capabilities",
        );
        for id in [EditorSetup, EditorCompile, EditorPackage, EditorE2e] {
            add(
                id,
                vscode,
                if manual {
                    "manual"
                } else {
                    "no_editor_change_or_request"
                },
            );
        }
        Portfolio::from_rows(obligations)
    }
}

impl ProductGateId {
    // Producer is the reusable workflow's caller result. Separate domains
    // prohibit treating policy inventory, Clippy, doctests or Perl as a
    // byproduct of default Nextest preparation. No row accepts cached status.
    fn producer(self) -> (&'static str, &'static str, &'static [Self]) {
        use ProductGateId::*;
        match self {
            Formatting => (GATES, "rustfmt", &[]),
            AgentSkills => (GATES, "repo-policy.dev", &[Formatting]),
            Precommit | Dependencies | ProcessPolicy | NetworkPolicy => {
                (GATES, "xtask.ci-policy", &[AgentSkills])
            }
            AllFeaturesCheck => (GATES, "ripr.all-targets.clippy.all-features", &[Precommit]),
            Clippy => (GATES, "workspace.all-targets.clippy.default", &[Precommit]),
            EvidencePromotionHonesty
            | Goldens
            | Fixtures
            | CapabilityProducers
            | CapabilityDocs
            | VerdictCorpora
            | PrEvidence
            | PrException
            | SchemaSweep => (GATES, "xtask.dev", &[Precommit]),
            WildcardRetention => (GATES, "wildcard-calibration", &[Goldens, Fixtures]),
            BasePreparation => (GATES, "git.base", &[AgentSkills]),
            BaseCompilerRecovery => (GATES, "git.base", &[BasePreparation]),
            BaseFormatRecovery => (GATES, "git.base", &[BaseCompilerRecovery]),
            BaseUserText => (GATES, "base.user-text", &[BaseFormatRecovery]),
            BaseMerge => (GATES, "git.merge-preview", &[Precommit]),
            WorkspaceDocTests => (GATES, "workspace.rustdoc.default", &[Precommit]),
            WorkspacePreparation => (TESTS, WORKSPACE_TESTS, &[]),
            CoveredBy | PartitionOne | PartitionTwo => {
                (TESTS, WORKSPACE_TESTS, &[WorkspacePreparation])
            }
            WorkspaceTests => (TESTS, "nextest.exact-cover", &[PartitionOne, PartitionTwo]),
            PerlTests => (TESTS, "ripr.lib.test.default+lang-perl", &[]),
            RustOnlyClippy => (TESTS, "ripr.lib.clippy.no-default+lang-rust", &[]),
            DocsPreflight => (DOCS, "repo-policy.dev", &[]),
            DocsInventory => (DOCS, "git.docs-inventory", &[DocsPreflight]),
            DocsContracts => (DOCS, "xtask.test.default", &[DocsInventory]),
            DocsPrecommit => (DOCS, "xtask.precommit", &[DocsInventory]),
            DocsGuides => (DOCS, "ripr+repo-policy.test.default", &[DocsInventory]),
            DocsCapabilities => (DOCS, "xtask.dev", &[DocsInventory]),
            EditorSetup => (EDITOR, "editor.npm", &[]),
            EditorCompile => (EDITOR, "editor.npm", &[EditorSetup]),
            EditorPackage => (EDITOR, "editor.npm", &[EditorCompile]),
            EditorE2e => (EDITOR, "editor.xvfb", &[EditorPackage]),
        }
    }
}

impl Portfolio {
    fn from_rows(obligations: Vec<Obligation>) -> Result<Self, String> {
        let mut expected_results = BTreeMap::from([
            (GATES, "skipped"),
            (TESTS, "skipped"),
            (DOCS, "skipped"),
            (EDITOR, "skipped"),
        ]);
        let selected: BTreeSet<_> = obligations
            .iter()
            .filter(|r| r.disposition == "execute")
            .map(|r| r.id)
            .collect();
        let mut seen = BTreeSet::new();
        for row in &obligations {
            if !seen.insert(row.id) {
                return Err(format!("duplicate obligation {}", row.id));
            }
            if selected.contains(row.id) {
                if !row.dependencies.iter().all(|dep| selected.contains(dep)) {
                    return Err(format!("missing dependency for {}", row.id));
                }
                expected_results.insert(row.producer, "success");
            }
        }
        let rust = expected_results[GATES] == "success";
        let docs_only = expected_results[DOCS] == "success";
        if rust == docs_only || rust != (expected_results[TESTS] == "success") {
            return Err("incomplete or contradictory qualification portfolio".into());
        }
        let selection = Selection {
            rust,
            docs_only,
            vscode: expected_results[EDITOR] == "success",
            docs_markdown: selected.contains(ProductGateId::DocsGuides.as_str()),
            docs_capability: selected.contains(ProductGateId::DocsCapabilities.as_str()),
        };
        Ok(Self {
            selection,
            expected_results,
            obligations,
        })
    }
}
