//! Owners outside the standard golden and verdict-corpus layouts. Each family
//! declares its own row collection and authority; a matching id across two
//! unrelated families is insufficient evidence that their subjects coincide.
use super::{Artifact, Checked, Collector, Disposition, UNKNOWN, entries, field};
use serde_json::Value;
use std::collections::BTreeMap;

const SPOT: &str = "benchmarks/mutation_spot_check";
const FIXTURE_TABLES: &[(&str, &str, &str, &str)] = &[
    (
        "typescript-bun-ub-calibration",
        "cases",
        "typescript/bun/rust",
        "preview_calibration",
    ),
    (
        "cross-language-oracle-graph-corpus",
        "cases",
        "cross_language",
        "oracle_graph_expectation",
    ),
    (
        "bun-ub-cross-language-dogfood",
        "cases",
        "typescript/bun/rust",
        "cross_language_review",
    ),
    (
        "typescript-preview-false-actionable-audit",
        "cases",
        "typescript/javascript",
        "preview_audit",
    ),
    (
        "typescript-preview-repair-loop",
        "cases",
        "typescript/javascript",
        "repair_observation",
    ),
    ("perl-real-repo-evals", "cases", "perl", "retained_eval"),
    (
        "perl_packet_contract_migration",
        "cases",
        "perl",
        "packet_contract",
    ),
    (
        "perl_lsp_facts_exporter",
        "cases",
        "perl",
        "packet_contract",
    ),
    ("python-real-repo-evals", "cases", "python", "retained_eval"),
    (
        "python-real-repo-evals",
        "native_cases",
        "python",
        "eval_provenance",
    ),
    (
        "verification-plan-corpus",
        "scenarios",
        "cross_language",
        "verification_plan",
    ),
    (
        "evidence-quality-benchmark",
        "cases",
        "cross_language",
        "benchmark_expectation",
    ),
    (
        "real-repair-attempts",
        "cases",
        "cross_language",
        "repair_observation",
    ),
];

pub(super) fn collect(c: &mut Collector<'_>) -> Checked<()> {
    for &(family, key, language, kind) in FIXTURE_TABLES {
        let file = format!("fixtures/{family}/corpus.json");
        let doc = c.json(&file)?;
        for item in entries(&doc, key, &file)? {
            let id = field(item, "id", &file)?;
            let mut source = format!("{file}#{id}");
            for key in [
                "source_fixture",
                "input_root",
                "producer_inputs_dir",
                "packet",
                "expected_packet",
            ] {
                if let Some(reference) = item[key].as_str() {
                    c.require(reference)?;
                }
            }
            if let Some(manifest) = item["manifest"].as_str() {
                c.require(&format!("fixtures/{family}/{manifest}"))?;
            }
            if let Some(reference) = item["source_fixture"].as_str() {
                source = reference.into();
            }
            if let Some(reference) = item["source_ref"].as_str() {
                if reference.starts_with("fixtures/") {
                    c.require(reference)?;
                    source = reference.trim_end_matches("/input").into();
                } else {
                    // Published external identities and historical target/ paths are citations.
                    source = reference.into();
                }
            }
            if family == "bun-ub-cross-language-dogfood" {
                let refs = entries(item, "raw_evidence_refs", &file)?;
                let source_case = field(item, "source_case", &file)?;
                let reference = refs
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|r| {
                        r.split_once('#')
                            .is_some_and(|(_, fragment)| fragment == source_case)
                    })
                    .ok_or_else(|| {
                        format!("unresolved Bun source case {source_case} in {file}#{id}")
                    })?;
                let (path, _) = reference
                    .split_once('#')
                    .ok_or_else(|| format!("missing source locator in {reference}"))?;
                c.require(path)?;
                let source_corpus = c.json(path)?;
                if !entries(&source_corpus, "cases", path)?
                    .iter()
                    .any(|case| case["id"] == source_case)
                {
                    return Err(format!("absent source case {reference}"));
                }
                source = reference.into();
            }
            let mut row = Artifact::new(
                &file,
                id,
                &source,
                language,
                kind,
                "retained_contract",
                Disposition::RetainAsOutputContractOnly,
            );
            row.product_output_authority = item["authority_boundary"]
                .as_str()
                .or(doc["authority_boundary"].as_str())
                .unwrap_or("Declared expectation or recorded output in retained corpus")
                .into();
            if kind == "eval_provenance" {
                row.product_output_authority = UNKNOWN.into();
                row.provenance = field(item, "authority", &file)?.into();
                row.disposition = Disposition::ReuseDirectly;
            }
            if let Some(verdict) = item["manual_verdict"].as_str() {
                row.truth_authority = format!("Retained manual advisory review: {verdict}");
                row.disposition = Disposition::AdaptAsLanguagePack;
            }
            if let Some(reference) = item["fixture_reference"].as_str() {
                row.provenance = reference.into();
                row.limitation = "Historical benchmark citations can name prose, retired tests, and proposed fixtures.".into();
            }
            for key in [
                "risk_class",
                "oracle_shape",
                "evidence_class",
                "repair_kind",
                "packet_schema",
            ] {
                if let Some(value) = item[key].as_str() {
                    row.concept_families.push(value.into());
                }
            }
            c.add(row)?;
        }
    }
    let mut external = Artifact::new(
        "docs/semantic-evidence-inventory.md",
        "external-perl-language-facts",
        "EffortlessMetrics/perl-lsp-swarm/perl-corpus",
        "perl",
        "external_language_reference",
        "external_language_facts",
        Disposition::OutOfScopeWithReason,
    );
    external.provenance = "https://github.com/EffortlessMetrics/ripr-swarm/issues/6325".into();
    external.limitation = "Upstream Perl construct and parser facts have no pinned local semantic case in this inventory.".into();
    c.add(external)?;
    python_bundles(c)?;
    calibration(c)?;
    repositories(c)?;
    rust_repair(c)?;
    capabilities(c)?;
    for language in ["rust", "python", "typescript", "perl"] {
        regressions(
            c,
            &format!("crates/ripr/src/analysis/language/{language}"),
            language,
        )?;
    }
    Ok(())
}

fn python_bundles(c: &mut Collector<'_>) -> Checked<()> {
    let root = "fixtures/python-real-repo-evals";
    for family in ["itsdangerous-future-age", "werkzeug-multiple-cookie"] {
        let source = format!("{root}/{family}");
        let manifest = format!("{source}/manifest.json");
        let doc = c.json(&manifest)?;
        let pin = doc["fixed"]
            .as_str()
            .or(doc["upstream"]["fixed"].as_str())
            .ok_or("missing fixed Python revision")?;
        let mut row = Artifact::new(
            &manifest,
            "",
            &source,
            "python",
            "retained_subject",
            "upstream_regression",
            Disposition::ReuseDirectly,
        );
        row.provenance = pin.into();
        c.add(row)?;
        let oracle = format!("{source}/oracle.json");
        let mut judgment = Artifact::new(
            &oracle,
            "",
            &source,
            "python",
            "upstream_oracle",
            "retained_native_oracle",
            Disposition::AdaptAsLanguagePack,
        );
        let oracle_doc = c.json(&oracle)?;
        judgment.truth_authority = oracle_doc["expected_labels_authority"]
            .as_str()
            .or(oracle_doc["authority"].as_str())
            .ok_or_else(|| format!("missing upstream oracle authority in {oracle}"))?
            .into();
        c.add(judgment)?;
        let native_file = if family == "itsdangerous-future-age" {
            "evidence/native.json"
        } else {
            "evidence/locked-oracle-junit.xml"
        };
        let mut runtime = Artifact::new(
            &format!("{source}/{native_file}"),
            "",
            &source,
            "python",
            "upstream_native_replay",
            "historical_runtime",
            Disposition::RetainAsLinkedRuntimeEvidence,
        );
        runtime.runtime_evidence_authority = "Retained native Python replay".into();
        c.add(runtime)?;
        if let Some(revision) = doc["analyzer"]["source"].as_str() {
            let file = format!("{source}/evidence/analysis-observations.json");
            let mut observation = Artifact::new(
                &file,
                "",
                &source,
                "python",
                "labeling_observation",
                "historical_product_output",
                Disposition::RetainAsOutputContractOnly,
            );
            observation.product_output_authority =
                "Historical analyzer observation on the retained reduction".into();
            observation.provenance = revision.into();
            c.add(observation)?;
        }
    }
    Ok(())
}

pub(super) fn mutation_receipt(
    edit: &Value,
    receipt: &Value,
    id: &str,
    plan: &str,
    file: &str,
    language: &str,
) -> Checked<Artifact> {
    let mut differences = Vec::new();
    for key in [
        "subject",
        "file",
        "operator_family",
        "mutator",
        "original",
        "mutated",
    ] {
        let planned = field(edit, key, plan)?;
        // Both producers strip indentation from the two receipt snippets.
        let expected = if matches!(key, "original" | "mutated") {
            planned.trim()
        } else {
            planned
        };
        if field(receipt, key, file)? != expected {
            differences.push(key);
        }
    }
    let mut row = Artifact::new(
        file,
        id,
        &format!("{plan}#{id}"),
        language,
        "mutation_receipt",
        "historical_runtime",
        Disposition::RetainAsLinkedRuntimeEvidence,
    );
    if !differences.is_empty() {
        row.source = row.artifact_id.clone();
        row.disposition = Disposition::RetainAsHistorical;
        row.limitation = format!(
            "Unlinked historical receipt. The edit in {plan}#{id} differs in {}. Its outcome applies only to the recorded edit.",
            differences.join(", ")
        );
    }
    row.runtime_evidence_authority = field(receipt, "runtime_outcome", file)?.into();
    row.product_output_authority = receipt["ripr_classification"]
        .as_str()
        .unwrap_or(UNKNOWN)
        .into();
    row.concept_families
        .push(field(receipt, "operator_family", file)?.into());
    Ok(row)
}

fn calibration(c: &mut Collector<'_>) -> Checked<()> {
    for language in ["python", "typescript"] {
        let plan = format!("{SPOT}/{language}-calibration.json");
        let doc = c.json(&plan)?;
        for subject in entries(&doc, "subjects", &plan)? {
            c.require(field(subject, "path", &plan)?)?;
        }
        let mut planned = BTreeMap::new();
        for item in entries(&doc, "mutants", &plan)? {
            let id = field(item, "id", &plan)?;
            let source = format!("{plan}#{id}");
            let mut row = Artifact::new(
                &plan,
                id,
                &source,
                language,
                "mutation_plan",
                "planned_mutant",
                Disposition::ReuseDirectly,
            );
            row.concept_families
                .push(field(item, "operator_family", &plan)?.into());
            c.add(row)?;
            planned.insert(id, item);
        }
        let file = format!("{SPOT}/{language}-calibration-receipt.json");
        let receipt = c.json(&file)?;
        for item in entries(&receipt, "mutants", &file)? {
            let id = field(item, "id", &file)?;
            let edit = planned
                .get(id)
                .ok_or_else(|| format!("unknown planned mutant {id} in {file}"))?;
            c.add(mutation_receipt(edit, item, id, &plan, &file, language)?)?;
        }
    }
    Ok(())
}

fn repositories(c: &mut Collector<'_>) -> Checked<()> {
    let catalogs = [
        (
            "benchmarks/rust_corpus/manifest.json",
            "repos",
            "id",
            "rust",
        ),
        (
            "benchmarks/real_crate_dogfood/manifest.json",
            "cases",
            "id",
            "rust",
        ),
        (
            "benchmarks/pilot_ranking/manifest.json",
            "repos",
            "id",
            "rust",
        ),
        (
            "benchmarks/mutation_spot_check/corpus.json",
            "repos",
            "name",
            "rust",
        ),
        (
            "benchmarks/mutation_spot_check/corpus-typescript.json",
            "packages",
            "name",
            "typescript",
        ),
        (
            "benchmarks/mutation_spot_check/corpus-python.json",
            "packages",
            "name",
            "python",
        ),
        (
            "benchmarks/mutation_spot_check/corpus-python-mutmut.json",
            "packages",
            "name",
            "python",
        ),
        (
            "fixtures/python-eval-sweep/manifest.json",
            "repos",
            "id",
            "python",
        ),
    ];
    for (file, key, id_key, language) in catalogs {
        let doc = c.json(file)?;
        for item in entries(&doc, key, file)? {
            let id = field(item, id_key, file)?;
            let repo = field(item, "url", file)?;
            let revision = ["sha", "revision", "rev"]
                .iter()
                .find_map(|key| item[key].as_str())
                .ok_or_else(|| format!("missing repository revision in {file}#{id}"))?;
            let pin = format!("{repo}@{revision}");
            let mut row = Artifact::new(
                file,
                id,
                &pin,
                language,
                "repository_manifest",
                "repository_provenance",
                Disposition::ReuseDirectly,
            );
            row.provenance = pin;
            if let Some(diff) = item["synthetic_diff"].as_str() {
                c.require(diff)?;
                row.source = diff.into();
            }
            c.add(row)?;
        }
    }
    Ok(())
}

fn rust_repair(c: &mut Collector<'_>) -> Checked<()> {
    let dir = "metrics/rust-repair-trust";
    for (name, group, key, kind) in [
        ("corpus", "exclusions", "exclusion_id", "repair_exclusion"),
        (
            "corpus",
            "observations",
            "observation_id",
            "repair_observation",
        ),
        (
            "3074-post-2933-observations",
            "subjects",
            "observation_id",
            "repair_observation",
        ),
    ] {
        let file = format!("{dir}/{name}.json");
        let doc = c.json(&file)?;
        for item in entries(&doc, group, &file)? {
            let id = field(item, key, &file)?;
            let source = item["canonical_candidate_id"].as_str().unwrap_or(id);
            let mut row = Artifact::new(
                &file,
                id,
                source,
                "rust",
                kind,
                "historical_review",
                Disposition::OutOfScopeWithReason,
            );
            row.limitation = item["reason"]
                .as_str()
                .or(item["claim_boundary"].as_str())
                .unwrap_or("A retained repair review is advisory evidence.")
                .into();
            if group != "exclusions" {
                row.product_output_authority = "Retained static review observation".into();
                row.disposition = Disposition::RetainAsOutputContractOnly;
            }
            row.provenance = item["analyzed_head_sha"].as_str().unwrap_or(UNKNOWN).into();
            c.add(row)?;
        }
    }
    let file = format!("{dir}/1601-current-1580-observation.json");
    let item = c.json(&file)?;
    let mut row = Artifact::new(
        &file,
        "",
        field(&item, "canonical_candidate_id", &file)?,
        "rust",
        "repair_observation",
        "historical_review",
        Disposition::RetainAsOutputContractOnly,
    );
    row.product_output_authority = field(&item, "observation_id", &file)?.into();
    c.add(row)
}

fn capabilities(c: &mut Collector<'_>) -> Checked<()> {
    let file = "metrics/capabilities.toml";
    let (capabilities, errors) = crate::parse_capabilities_manifest(&c.require(file)?)?;
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    for capability in capabilities {
        let id = capability.id.ok_or("capability missing id")?;
        let mut row = Artifact::new(
            file,
            &id,
            &format!("capability:{id}"),
            "cross_language",
            "capability_declaration",
            "governed_capability",
            Disposition::ReuseDirectly,
        );
        row.capability_authority = capability.status.unwrap_or_else(|| UNKNOWN.into());
        row.provenance = capability.spec.unwrap_or_else(|| file.into());
        row.limitation = "The capability ledger owns its declared status; this inventory confers no support promotion.".into();
        c.add(row)?;
    }
    Ok(())
}

pub(super) fn declares_test(text: &str) -> bool {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, ast, ast::HasAttrs};

    // A doc comment or raw fixture string can contain a complete test program.
    // Count only attributes attached to actual Rust functions in this file.
    text.contains("test")
        && SourceFile::parse(text, Edition::Edition2024)
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .any(|function| {
                function
                    .attrs()
                    .any(|attr| attr.as_simple_atom().as_deref() == Some("test"))
            })
}

fn regressions(c: &mut Collector<'_>, path: &str, language: &str) -> Checked<()> {
    for file in c.children(path)? {
        let actual = c.require(&file)?;
        if actual.is_dir() {
            regressions(c, &file, language)?;
            continue;
        }
        if !file.ends_with(".rs") {
            continue;
        }
        let text = std::fs::read_to_string(&actual).map_err(|e| format!("read {file}: {e}"))?;
        if !declares_test(&text) {
            continue;
        }
        let mut row = Artifact::new(
            &file,
            "",
            &file,
            language,
            "language_regression_tests",
            "test_module",
            Disposition::RequiresIndependentJudgment,
        );
        row.product_output_authority =
            "Expected behavior in the language adapter test module".into();
        row.limitation = "File-level inventory of declared tests. No macro expansion or execution. Individual assertions require independent review for reuse as semantic truth.".into();
        c.add(row)?;
    }
    Ok(())
}
