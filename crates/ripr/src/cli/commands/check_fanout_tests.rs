#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn custody_fixture(label: &str) -> Result<(Fixture, CheckInput, PathBuf), String> {
    let dir = super::super::tests::unique_command_test_dir(label);
    let root = dir.join("input");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    for (name, text) in [
        ("lib.rs", "pub fn f() {}"),
        ("input.diff", "diff"),
        ("ripr.toml", "[languages]\nenabled = [\"rust\"]\n"),
        ("facts.json", "{}"),
    ] {
        std::fs::write(root.join(name), text).map_err(|e| e.to_string())?;
    }
    let input = CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("input.diff")),
        perl_facts_path: Some(root.join("facts.json")),
        ..CheckInput::default()
    };
    Ok((Fixture(dir.clone()), input, dir.join("outputs")))
}

#[test]
fn fanout_detects_diff_config_suppression_source_facts_and_membership_drift() -> Result<(), String>
{
    for name in [
        "input.diff",
        "ripr.toml",
        "lib.rs",
        "facts.json",
        ".ripr/suppressions.toml",
        "new_test.py",
    ] {
        let (_fixture, input, destination) = custody_fixture("fanout-drift")?;
        let mut custody = Custody::capture(&input, &destination)?;
        custody.bind_config(&RiprConfig::default())?;
        let path = input.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, "changed").map_err(|e| e.to_string())?;
        assert!(custody.verify().is_err(), "{name} drift must refuse");
    }
    let (_fixture, input, destination) = custody_fixture("fanout-date")?;
    let custody = Custody::capture(&input, &destination)?;
    assert!(custody.verify_date("0000-00-00").is_err());
    Ok(())
}

#[test]
fn fanout_partial_member_manifest_and_late_drift_fail_without_completion() -> Result<(), String> {
    for failure in ["member", "manifest", "drift"] {
        let (_fixture, input, destination) = custody_fixture("fanout-write")?;
        let custody = Custody::capture(&input, &destination)?;
        let second = if failure == "member" {
            "missing/detail.json"
        } else {
            "detail.json"
        };
        let mut documents = vec![("badge.json", "first".into()), (second, "second".into())];
        if failure == "manifest" {
            documents.push(("manifest.pending", "collision".into()));
        }
        let result = publish(
            &destination,
            &documents,
            serde_json::Value::Null,
            true,
            true,
            None,
            || {
                if failure == "drift" {
                    std::fs::write(input.root.join("lib.rs"), "changed")
                        .map_err(|e| e.to_string())?;
                }
                custody.verify()
            },
        );
        assert!(result.is_err(), "{failure} must fail");
        assert!(
            destination.join("badge.json").is_file(),
            "partial output control must be nonempty"
        );
        assert!(
            !destination.join("manifest.json").exists(),
            "{failure} must not publish completion"
        );
    }
    Ok(())
}

#[test]
fn fanout_input_byte_cap_is_enforced_before_allocation() -> Result<(), String> {
    let (_fixture, input, destination) = custody_fixture("fanout-byte-cap")?;
    let file = std::fs::File::create(input.root.join("large.bin")).map_err(|e| e.to_string())?;
    file.set_len(MAX_INPUT_BYTES + 1)
        .map_err(|e| e.to_string())?;
    let result = Custody::capture(&input, &destination);
    assert!(matches!(result, Err(error) if error.contains("128 MiB")));
    Ok(())
}

#[test]
fn fanout_output_caps_cover_members_and_manifest() -> Result<(), String> {
    let (_fixture, _input, destination) = custody_fixture("fanout-output-cap")?;
    let too_large = vec![("badge.json", "x".repeat(MAX_OUTPUT_BYTES + 1))];
    assert!(
        publish(
            &destination,
            &too_large,
            serde_json::Value::Null,
            true,
            true,
            None,
            || Ok(())
        )
        .is_err()
    );
    assert!(
        !destination.exists(),
        "oversized member must fail before publication"
    );
    let identity = serde_json::json!({"large": "\n".repeat(MAX_OUTPUT_BYTES / 2)});
    assert!(
        publish(
            &destination,
            &[("badge.json", "small".into())],
            identity,
            true,
            true,
            None,
            || Ok(())
        )
        .is_err()
    );
    assert!(
        destination.join("badge.json").exists(),
        "manifest-size partial output control"
    );
    assert!(!destination.join("manifest.json").exists());
    Ok(())
}

#[test]
fn fanout_auxiliary_binding_does_not_hide_new_workspace_inputs() -> Result<(), String> {
    let (_fixture, input, destination) = custody_fixture("fanout-binding-membership")?;
    let mut custody = Custody::capture(&input, &destination)?;
    custody.verify()?;
    std::fs::write(input.root.join("new_source.rs"), "pub fn newly_added() {}")
        .map_err(|e| e.to_string())?;
    let observed = custody.observe()?;
    assert!(custody.extend_auxiliary(observed).is_err());
    assert!(
        custody.verify().is_err(),
        "failed extension must retain the original custody"
    );
    Ok(())
}

#[test]
fn fanout_refuses_input_mutations_at_the_native_analysis_boundary() -> Result<(), String> {
    struct Mutator {
        path: PathBuf,
        result: std::cell::RefCell<Option<Result<(), String>>>,
    }
    impl crate::app::AnalysisProgressSink for Mutator {
        fn emit(&self, event: crate::app::AnalysisProgressEvent) {
            if event.stage == crate::app::AnalysisProgressStage::BuildingOutput {
                let result = (|| {
                    if let Some(parent) = self.path.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(&self.path, "changed during native analysis")
                        .map_err(|e| e.to_string())
                })();
                *self.result.borrow_mut() = Some(result);
            }
        }
    }
    for name in [
        "input.diff",
        "ripr.toml",
        ".ripr/suppressions.toml",
        "lib.rs",
    ] {
        let (_fixture, mut input, destination) = custody_fixture("fanout-native-drift")?;
        input.perl_facts_path = None;
        std::fs::write(input.root.join("Cargo.toml"), "[package]\nname = \"native-drift\"\nversion = \"0.0.0\"\n[lib]\npath = \"lib.rs\"\n[workspace]\n").map_err(|e| e.to_string())?;
        std::fs::write(
            input.root.join("lib.rs"),
            "pub fn positive(v: i32) -> bool { v > 0 }\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(input.root.join("input.diff"), "--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1 @@\n-pub fn positive(v: i32) -> bool { v >= 0 }\n+pub fn positive(v: i32) -> bool { v > 0 }\n").map_err(|e| e.to_string())?;
        let mut custody = Custody::capture(&input, &destination)?;
        let config = crate::config::load_for_root(&input.root)?;
        custody.bind_config(&config)?;
        let before = crate::analysis::diff_pipeline_entry_count(&input.root)?;
        let sink = Mutator {
            path: input.root.join(name),
            result: std::cell::RefCell::new(None),
        };
        let output = crate::app::check_with_progress_core(
            input.clone(),
            &config,
            crate::app::AnalysisProgressScope::Diff,
            Some(&sink),
        )
        .map_err(|e| e.to_string())?;
        sink.result
            .into_inner()
            .ok_or("native mutation observer was not reached")??;
        assert!(
            !output.findings.is_empty(),
            "nonempty native analysis control"
        );
        assert_eq!(
            crate::analysis::diff_pipeline_entry_count(&input.root)? - before,
            1
        );
        assert!(custody.verify().is_err(), "{name} mutation must refuse");
        assert!(!destination.exists(), "drift must not admit an output set");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn fanout_refuses_output_parent_identity_drift() -> Result<(), String> {
    let (fixture, input, destination) = custody_fixture("fanout-output-parent")?;
    let first = fixture.0.join("first");
    let second = fixture.0.join("second");
    let link = fixture.0.join("selected");
    std::fs::create_dir(&first).map_err(|e| e.to_string())?;
    std::fs::create_dir(&second).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&first, &link).map_err(|e| e.to_string())?;
    let requested = link.join(destination.file_name().ok_or("missing destination name")?);
    let custody = Custody::capture(&input, &requested)?;
    custody.verify()?;
    std::fs::remove_file(&link).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&second, &link).map_err(|e| e.to_string())?;
    assert!(custody.verify().is_err());
    assert_eq!(custody.destination(), first.join("outputs"));
    assert!(!first.join("outputs").exists());
    assert!(!second.join("outputs").exists());
    Ok(())
}

// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn fanout_input_identity_keeps_non_utf8_paths_without_panicking() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;
    let (_fixture, input, destination) = custody_fixture("fanout-path-bytes")?;
    let name = std::ffi::OsString::from_vec(b"source-\xff.rs".to_vec());
    std::fs::write(input.root.join(name), "pub fn f() {}").map_err(|e| e.to_string())?;
    let custody = Custody::capture(&input, &destination)?;
    let identity = custody.identity(&input, &RiprConfig::default());
    let text = serde_json::to_string(&identity).map_err(|e| e.to_string())?;
    assert!(text.contains("observed_inputs"));
    custody.verify()?;
    Ok(())
}

#[test]
fn fanout_enters_diff_pipeline_once() -> Result<(), String> {
    let dir = super::super::tests::unique_command_test_dir("fanout");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _guard = Fixture(dir.clone());
    let root = dir.join("input");
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"fanout-unit\"\nversion = \"0.0.0\"\n[lib]\npath = \"lib.rs\"\n[workspace]\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("lib.rs"), "pub fn value() -> bool { true }\n")
        .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\"]\n",
    )
    .map_err(|e| e.to_string())?;
    let diff = dir.join("input.diff");
    std::fs::write(&diff, "--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1 @@\n-pub fn value() -> bool { false }\n+pub fn value() -> bool { true }\n")
        .map_err(|e| e.to_string())?;
    let destination = dir.join("outputs");
    let before = crate::analysis::diff_pipeline_entry_count(&root)?;
    let result = super::super::check::check(&[
        "--root".into(),
        root.display().to_string(),
        "--diff".into(),
        diff.display().to_string(),
        "--output-dir".into(),
        destination.display().to_string(),
        "--quiet".into(),
    ]);
    assert!(result.is_ok(), "native output set must run: {result:?}");
    assert!(destination.join("manifest.json").is_file());
    assert_eq!(
        crate::analysis::diff_pipeline_entry_count(&root)? - before,
        1,
        "fan-out must enter the actual diff pipeline exactly once"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn fanout_refusal_after_parent_retarget_publishes_only_to_captured_destination()
-> Result<(), String> {
    for label in ["captured", "requested"] {
        let (fixture, input, _) = custody_fixture("fanout-retarget-refusal")?;
        let parent_a = fixture.0.join(format!("kept-{label}"));
        let parent_b = fixture.0.join(format!("retargeted-{label}"));
        std::fs::create_dir(&parent_a).map_err(|e| e.to_string())?;
        std::fs::create_dir(&parent_b).map_err(|e| e.to_string())?;
        let link = fixture.0.join(format!("link-{label}"));
        std::os::unix::fs::symlink(&parent_a, &link).map_err(|e| e.to_string())?;
        let custody = Custody::capture(&input, &link.join("outputs"))?;
        std::fs::remove_file(&link).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&parent_b, &link).map_err(|e| e.to_string())?;
        let requested = link.join("outputs");
        let message = if label == "captured" {
            let destination = super::refusal_destination(Some(&custody), Some(&requested))
                .ok_or("custody refusal destination must exist")?;
            assert_eq!(destination, custody.destination());
            assert_ne!(destination, requested.as_path());
            refuse(
                Some(destination),
                &input,
                OutputFormat::Json,
                "retarget refusal",
            )
        } else {
            // Known-wrong control: the requested path re-resolves through
            // the retargeted link at write time and must stay detectable.
            refuse(
                Some(&requested),
                &input,
                OutputFormat::Json,
                "retarget control",
            )
        };
        assert!(message.contains("retarget"), "{label}: {message}");
        let manifest = if label == "captured" {
            assert!(
                !parent_b.join("outputs").exists(),
                "retargeted parent must not receive the refusal set"
            );
            custody.destination().join("manifest.json")
        } else {
            parent_b.join("outputs").join("manifest.json")
        };
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(manifest).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        assert_eq!(manifest["identity"]["binding"], "refused_incomplete");
        assert_eq!(manifest["complete_set"], false);
        assert_eq!(manifest["command_success"], false);
    }
    Ok(())
}
