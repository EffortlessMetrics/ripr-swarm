use super::{Artifact, Checked, Collector, Disposition, entries, field};
use crate::{python_judged_panel as python, rust_judged_panel as rust};

const RUST: &str = "metrics/rust-judged-behavior-panel";

pub(super) fn collect(c: &mut Collector<'_>) -> Checked<()> {
    c.check_tree(RUST)?;
    c.check_tree("fixtures/python-judged-pr-panel")?;
    for path in python::INVENTORY_PATHS {
        c.require(path)?;
    }
    for envelope in python::load_validated_inventory(c.root, &python::INVENTORY_PATHS)? {
        for item in envelope.envelope.items {
            c.require(&item.diff_path)?;
            let judged = python::row_kind(&item) == python::RowKind::Judged;
            let mut row = Artifact::new(
                &envelope.display,
                &item.id,
                &item.diff_path,
                "python",
                "python_panel_item",
                "historical_selection",
                Disposition::RequiresIndependentJudgment,
            );
            if judged {
                row.truth_authority = format!(
                    "{}: {}",
                    item.judgment_source
                        .non_blank_value()
                        .unwrap_or("historical judgment"),
                    item.expected_classification
                        .non_blank_value()
                        .unwrap_or("unclassified")
                );
                row.disposition = Disposition::AdaptAsLanguagePack;
            }
            row.provenance = format!("{}; diff {}", item.repo, item.diff_path);
            row.concept_families = item.shape;
            c.add(row)?;
            if let Some(label) = item.actual_classification.non_blank_value() {
                let mut observed = Artifact::new(
                    &envelope.display,
                    &format!("{}/actual_classification", item.id),
                    &item.diff_path,
                    "python",
                    "panel_observation",
                    "historical_product_output",
                    Disposition::RetainAsOutputContractOnly,
                );
                observed.product_output_authority = label.into();
                c.add(observed)?;
            }
        }
    }
    rust::check_at(c.root)?;
    for file in [rust::MANIFEST_PATH, rust::RELEASE_SELECTION_PATH] {
        let doc = c.json(file)?;
        for item in entries(&doc, "items", file)? {
            let id = field(item, "id", file)?;
            let source = format!("rust-panel:{id}");
            let diff = field(item, "diff_path", file)?;
            c.require(diff)?;
            let mut row = Artifact::new(
                file,
                id,
                &source,
                "rust",
                "rust_panel_selection",
                "historical_selection",
                Disposition::RequiresIndependentJudgment,
            );
            if let Some(judgment) = item["judgment_source"].as_str() {
                row.truth_authority = format!(
                    "{}: {}",
                    judgment,
                    field(item, "expected_classification", file)?
                );
                row.disposition = Disposition::AdaptAsLanguagePack;
            }
            row.provenance = format!("{}; {diff}", field(item, "repository", file)?);
            row.concept_families
                .push(field(item, "behavior_family", file)?.into());
            c.add(row)?;
        }
    }
    let judgments = format!("{RUST}/release-judgments.json");
    let doc = c.json(&judgments)?;
    for item in entries(&doc, "judgments", &judgments)? {
        let id = field(item, "case_id", &judgments)?;
        let mut row = Artifact::new(
            &judgments,
            id,
            &format!("rust-panel:{id}"),
            "rust",
            "terminal_judgment",
            "historical_judgment",
            Disposition::AdaptAsLanguagePack,
        );
        row.truth_authority = field(item, "terminal", &judgments)?.into();
        c.add(row)?;
    }
    for (name, array, kind) in [
        ("rolling-observation", "observations", "panel_observation"),
        ("feedback-ledger", "rows", "panel_feedback"),
        ("calibration-scorecard", "cases", "calibration_status"),
    ] {
        let file = format!("{RUST}/{name}.json");
        let doc = c.json(&file)?;
        for item in entries(&doc, array, &file)? {
            let id = field(item, "case_id", &file)?;
            let mut row = Artifact::new(
                &file,
                id,
                &format!("rust-panel:{id}"),
                "rust",
                kind,
                "historical_panel_record",
                Disposition::RequiresIndependentJudgment,
            );
            if name == "rolling-observation" {
                row.product_output_authority = "Retained rolling classification".into();
                row.disposition = Disposition::RetainAsOutputContractOnly;
            }
            if let Some(digest) = item["receipt_digest"].as_str() {
                row.runtime_evidence_authority =
                    format!("{}; {digest}", field(item, "runtime_result", &file)?);
                row.disposition = Disposition::RetainAsLinkedRuntimeEvidence;
            }
            c.add(row)?;
        }
    }
    packets(c)
}

pub(super) fn verify_packet(
    c: &mut Collector<'_>,
    path: &str,
    id: &str,
    digest: &str,
) -> Checked<()> {
    let bytes = std::fs::read(c.require(path)?).map_err(|e| format!("read {path}: {e}"))?;
    if format!(
        "sha256:{}",
        crate::python_judged_panel_replay::sha256_hex(&bytes)
    ) != digest
    {
        return Err(format!("packet digest mismatch: {path}"));
    }
    let text = std::str::from_utf8(&bytes).map_err(|e| format!("read {path}: {e}"))?;
    let packet = python::parse_json_without_duplicate_keys(text)
        .map_err(|e| format!("parse {path}: {e}"))?;
    if field(&packet, "case_id", path)? != id {
        return Err(format!("packet case mismatch: {path}"));
    }
    Ok(())
}

fn packets(c: &mut Collector<'_>) -> Checked<()> {
    let current = format!("{RUST}/portable/current.json");
    let pointer = c.json(&current)?;
    let selected = field(&pointer, "index_path", &current)?;
    c.require(selected)?;
    let generations = format!("{RUST}/portable/generations");
    for generation in c.children(&generations)? {
        let file = format!("{generation}/packet-index.json");
        let index = c.json(&file)?;
        let generation_id = field(&index, "generation_id", &file)?;
        if generation != format!("{generations}/{generation_id}") {
            return Err(format!("wrong packet generation in {file}"));
        }
        for item in entries(&index, "packets", &file)? {
            let id = field(item, "case_id", &file)?;
            for (key, kind) in [
                ("packet_path", "panel_replay_packet"),
                ("attestation_path", "panel_attestation"),
            ] {
                if key == "attestation_path" && item.get(key).is_none() {
                    continue;
                }
                let path = field(item, key, &file)?;
                let (dir, digest) = if key == "packet_path" {
                    ("packets", "packet_sha256")
                } else {
                    ("attestations", "attestation_sha256")
                };
                if path != format!("{generation}/{dir}/{id}.json") {
                    return Err(format!("wrong {key} for {id} in {file}"));
                }
                verify_packet(c, path, id, field(item, digest, &file)?)?;
                let mut row = Artifact::new(
                    path,
                    "",
                    &format!("rust-panel:{id}"),
                    "rust",
                    kind,
                    "retained_replay",
                    Disposition::RetainAsOutputContractOnly,
                );
                if key == "packet_path" {
                    row.product_output_authority =
                        "Recorded replay for the packet's subject and producer".into();
                }
                let state = if file == selected {
                    "selected retained generation"
                } else {
                    "historical generation"
                };
                row.provenance = format!("{state}; {}", field(&index, "generation_id", &file)?);
                c.add(row)?;
            }
        }
    }
    Ok(())
}
