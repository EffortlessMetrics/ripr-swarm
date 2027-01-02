//! RIPR-SPEC-0108. A generation refresh must preserve pins and judgments.
use super::*;
use serde_json::json;

fn pin(name: &str) -> Value {
    json!({"report": name, "cache_schema_version": "1.9", "reason": "keep ] exactly"})
}

#[test]
fn both_orders_preserve_every_pin_and_only_replace_the_array() -> Result<(), String> {
    let a = json!({KEY: [pin("c"), pin("a")]});
    let b = json!({KEY: [pin("b"), pin("c")]});
    let ab = pin_union(&a, Some(&b))?;
    let ba = pin_union(&b, Some(&a))?;
    let before = r#"{ "cases" : [{"report_cache_schema_pins":[]}], "report_cache_schema_pins" : [], "other":  42 }"#;
    let out = replace_pins(before, &ab)?;
    assert_eq!(out, replace_pins(before, &ba)?);
    assert_eq!(out, replace_pins(&out, &ab)?);
    assert!(out.starts_with(
        r#"{ "cases" : [{"report_cache_schema_pins":[]}], "report_cache_schema_pins" : ["#
    ));
    assert!(out.ends_with(r#"], "other":  42 }"#));
    assert_eq!(
        parse_json_rejecting_duplicate_keys(&out)?[KEY],
        json!([pin("a"), pin("b"), pin("c")])
    );
    Ok(())
}

#[test]
fn disagreements_and_lossy_unions_are_refused() {
    let a = json!({KEY: [pin("a")]});
    for field in ["cache_schema_version", "reason"] {
        let mut b = a.clone();
        b[KEY][0][field] = json!("1.8");
        for (left, right) in [(&a, &b), (&b, &a)] {
            assert!(
                pin_union(left, Some(right))
                    .is_err_and(|e| e.contains("conflict") && e.ends_with("for a"))
            );
        }
    }
    let mut extra = pin("a");
    extra["unknown"] = json!(true);
    for bad in [
        json!({}),
        json!({KEY: null}),
        json!({KEY: [{}]}),
        json!({KEY: [pin("a"), pin("a")]}),
        json!({KEY: [extra]}),
        json!({KEY: [pin(" a")]}),
    ] {
        assert!(pin_union(&a, Some(&bad)).is_err(), "{bad}");
    }
}

fn sealed_report(version: &str) -> String {
    let body = report(version).to_string();
    body.replace(
        CONTENT_DIGEST_PLACEHOLDER,
        &format!("sha256:{:x}", Sha256::digest(body.as_bytes())),
    )
}

fn case(name: &str) -> Value {
    json!({
        "id": name,
        "source_report": format!("fixtures/evidence-promotion-honesty-corpus/reports/{name}.json"),
        "report_subject": format!("fixtures/{name}"),
        "assertions": [{"type": "expected_repo_seam_grip"}]
    })
}

fn report(version: &str) -> Value {
    json!({
        "scope": "repo",
        "run_status": "complete",
        "source_subject": {
            "digest_algorithm": "sha256",
            "files": [{"path": "a.rs", "digest": "sha256:abc"}],
            "corpus": {"cache_schema_version": version, "files_content_hash": "abc"}
        },
        "analysis_inputs": {
            "analyzer_version": "0.11.0+0123456789012345678901234567890123456789+languages:rust=1"
        },
        "artifact": {
            "canonicalization": CONTENT_DIGEST_CANONICALIZATION,
            "content_sha256": CONTENT_DIGEST_PLACEHOLDER,
            "repository": {"root": "fixtures/a"},
            "analysis": {"input_identity": "input:v4:fixture"}
        },
        "seams": [{
            "owner": "f",
            "grip_class": "weak",
            "evidence_record": {"evidence_path": {"observe": {"summary": "bound"}}}
        }]
    })
}

#[test]
fn batch_selects_stale_inline_and_sidecar_reports_once() -> Result<(), Box<dyn std::error::Error>> {
    crate::tests::with_temp_cwd(
        "honesty-restack",
        |_| -> Result<(), Box<dyn std::error::Error>> {
            let path = Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS);
            fs::create_dir_all(path.with_file_name("cases"))?;
            fs::create_dir_all(path.with_file_name("reports"))?;
            let pinned = case("pinned");
            let pin_path = pinned["source_report"].as_str().ok_or("pin path")?;
            let required = ["inline", "sidecar", "current", "pinned"]
                .map(|name| case(name)["source_report"].clone());
            let local = json!({
                KEY: [],
                "report_digest_required": required,
                "cases": [case("inline"), case("current"), pinned]
            });
            let donor = json!({KEY: [pin(pin_path)]});
            fs::write(path, local.to_string())?;
            fs::write(
                path.with_file_name("cases/sidecar.json"),
                case("sidecar").to_string(),
            )?;
            for name in ["inline", "sidecar", "current", "pinned"] {
                fs::create_dir_all(format!("fixtures/{name}"))?;
                fs::write(format!("fixtures/{name}/Cargo.toml"), "")?;
                let version = if name == "current" { "1.10" } else { "1.9" };
                let sealed = sealed_report(version);
                fs::write(
                    case(name)["source_report"].as_str().ok_or("report path")?,
                    sealed,
                )?;
            }
            fs::write(path.with_file_name("reports/projection.json"), "{}")?;
            let mut corpus = read_evidence_promotion_corpus(path)?;
            let pins = pin_union(&corpus, Some(&donor))?;
            let mut repeated = corpus.clone();
            let mut same = case("inline");
            same["id"] = json!("same-report");
            repeated["cases"].as_array_mut().ok_or("cases")?.push(same);
            let targets = plan(&repeated, &pins, "1.10")?;
            assert_eq!(
                targets
                    .iter()
                    .map(|t| t.subject.as_str())
                    .collect::<Vec<_>>(),
                ["fixtures/inline", "fixtures/sidecar"]
            );
            assert!(plan(&corpus, &pins, "1.9").is_err());
            let mut missing = corpus.clone();
            missing["report_digest_required"] = json!([]);
            assert!(
                plan(&missing, &pins, "1.10").is_err_and(|e| e.contains("report_digest_required"))
            );
            let mut both = corpus.clone();
            both["cases"][0]["id"] = json!("current");
            assert!(plan(&both, &pins, "1.10").is_err_and(|e| e.contains("duplicate")));
            corpus["cases"][0]["report_subject"] = json!("fixtures/missing");
            assert!(plan(&corpus, &pins, "1.10").is_err_and(|e| e.contains("Cargo.toml")));
            corpus["cases"][0]["source_report"] = case("sidecar")["source_report"].clone();
            assert!(
                plan(&corpus, &pins, "1.10").is_err_and(|e| e.contains("conflicting subjects"))
            );
            Ok(())
        },
    )
}

#[test]
fn a_schema_refresh_cannot_change_sources_inputs_or_judgments() -> Result<(), String> {
    let mut target = Target {
        path: "a.json".into(),
        subject: "fixtures/a".into(),
        original: String::new(),
        report: report("1.9"),
    };
    let fresh = report("1.10");
    for root in [
        "fixtures/b",
        "D:subject",
        r"\subject",
        r"\\host",
        r"\\host\\bad",
        r"\\host\..\subject",
        r"\\?\D:subject",
        r"\\?\UNC\host",
    ] {
        target.report["artifact"]["repository"]["root"] = json!(root);
        assert!(
            check_fresh_capture(&target, &fresh, "1.10")
                .is_err_and(|e| e.contains("wrong report_subject")),
            "{root}"
        );
    }
    let changes = [
        ("/run_status", "partial"),
        ("/source_subject/corpus/cache_schema_version", "1.9"),
        (
            "/analysis_inputs/analyzer_version",
            "0.11.0+0123456789012345678901234567890123456789-dirty",
        ),
        ("/source_subject/files/0/digest", "sha256:changed"),
        ("/source_subject/corpus/files_content_hash", "changed"),
        ("/artifact/analysis/input_identity", "input:v4:other"),
        ("/seams/0/grip_class", "strong"),
        (
            "/seams/0/evidence_record/evidence_path/observe/summary",
            "changed",
        ),
    ];
    let drive = ["D:", "scratch", "subject"].join("\\");
    let slashed = ["d:", "scratch", "subject"].join("/");
    let verbatim = format!(r"\\?\{drive}");
    for root in [
        "fixtures/a",
        "/tmp/subject",
        &drive,
        &slashed,
        &verbatim,
        r"\\host\share\subject",
        r"\\?\UNC\host\share\subject",
    ] {
        target.report["artifact"]["repository"]["root"] = json!(root);
        check_fresh_capture(&target, &fresh, "1.10")?;
        // A legacy absolute root never waives the other checks.
        for (pointer, wrong) in changes {
            let mut other = fresh.clone();
            *other.pointer_mut(pointer).ok_or(pointer)? = json!(wrong);
            assert!(
                check_fresh_capture(&target, &other, "1.10").is_err(),
                "{root} {pointer}"
            );
        }
    }
    Ok(())
}

#[test]
fn preview_then_apply_a_donor_pin_without_recapturing_it() -> Result<(), Box<dyn std::error::Error>>
{
    crate::tests::with_temp_cwd(
        "honesty-restack-command",
        |_| -> Result<(), Box<dyn std::error::Error>> {
            let path = Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS);
            let source = Path::new(schema::SEAM_CACHE_SOURCE);
            fs::create_dir_all(source.parent().ok_or("schema directory")?)?;
            fs::write(source, r#"const CACHE_SCHEMA_VERSION: &str = "1.10";"#)?;
            fs::create_dir_all(path.with_file_name("reports"))?;
            let row = case("pinned");
            let report_path = row["source_report"].as_str().ok_or("path")?;
            let local = json!({
                KEY: [],
                "report_digest_required": [report_path],
                "cases": [row]
            })
            .to_string();
            fs::write(path, &local)?;
            let sealed = sealed_report("1.9");
            fs::write(report_path, &sealed)?;
            let args = ["--restack", "--pins-from", "other.json", "--write"].map(String::from);
            fs::write("other.json", json!({KEY: [pin(report_path)]}).to_string())?;
            recapture_report(&args[..3])?;
            assert_eq!(fs::read_to_string(path)?, local);
            recapture_report(&args)?;
            assert_eq!(
                read_evidence_promotion_corpus(path)?[KEY],
                json!([pin(report_path)])
            );
            assert!(recapture_report(&["pinned".into()]).is_err_and(|e| e.contains("is pinned")));
            assert!(recapture_report(&["--restack".into(), "--force".into()]).is_err());
            assert_eq!(fs::read_to_string(report_path)?, sealed);
            Ok(())
        },
    )
}

#[test]
fn recheck_binds_copied_subject_bytes_and_file_set() -> Result<(), Box<dyn std::error::Error>> {
    crate::tests::with_temp_cwd(
        "recapture-inputs",
        |_| -> Result<(), Box<dyn std::error::Error>> {
            let root = Path::new("fixtures/subject");
            let copy = Path::new("copy");
            let file = root.join("src/lib.rs");
            fs::create_dir_all(root.join("src"))?;
            fs::create_dir_all(root.join("target"))?;
            fs::write(&file, "before")?;
            let inputs = [(normalize_path(root), subject_files(root, Some(copy))?)];
            let output = "fixtures/report.json";
            fs::write(output, "old")?;
            let edits = [Edit {
                path: output.into(),
                original: "old".into(),
                next: "new".into(),
            }];
            fs::write(&file, "after!")?;
            assert_eq!(fs::read_to_string(copy.join("src/lib.rs"))?, "before");
            assert!(
                publish(&edits, &inputs).is_err_and(|e| e.contains("changed during recapture"))
            );
            assert_eq!(fs::read_to_string(output)?, "old");
            fs::write(&file, "before")?;
            fs::write(root.join("Cargo.toml"), "")?;
            assert!(publish(&edits, &inputs).is_err());
            assert_eq!(fs::read_to_string(output)?, "old");
            fs::rename(root.join("Cargo.toml"), root.join("target/ignored"))?;
            publish(&edits, &inputs)?;
            assert_eq!(fs::read_to_string(output)?, "new");
            Ok(())
        },
    )
}
