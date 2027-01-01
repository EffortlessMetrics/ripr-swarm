use super::*;

fn example(path: &str, authority: &str) -> Artifact {
    let mut row = Artifact::new(
        path,
        "",
        "shared source",
        "rust",
        "test_record",
        "retained_case",
        Disposition::ReuseDirectly,
    );
    row.truth_authority = authority.into();
    row
}

#[test]
fn citations_preserve_each_truth_owner_and_sort_independently_of_discovery() -> Checked<()> {
    fn artifacts(ordered: &[(&str, &str)]) -> Checked<Inventory> {
        let mut collector = Collector::new(Path::new(env!("CARGO_MANIFEST_DIR")));
        for (path, claim) in ordered {
            collector.add(example(path, claim))?;
        }
        Ok(collector.finish())
    }
    let a = ("src/main.rs", "judged weak");
    let b = ("Cargo.toml", "judged strong");
    let c = ("src/command.rs", UNKNOWN);
    let first = artifacts(&[a, b, c])?;
    let second = artifacts(&[c, b, a])?;
    let encode = |report: &Inventory| serde_json::to_vec_pretty(report).map_err(|e| e.to_string());
    if encode(&first)? != encode(&second)? || markdown(&first) != markdown(&second) {
        return Err("discovery order changed the serialized inventory".into());
    }
    let citations = first
        .source_artifacts
        .get("shared source")
        .ok_or("source identity missing")?;
    let owners = first
        .overlapping_truth_owners
        .get("shared source")
        .ok_or("overlapping truth disappeared")?;
    if first.source_artifacts.len() != 1
        || citations.len() != 3
        || owners.len() != 2
        || owners.get(a.0).map(String::as_str) != Some(a.1)
        || owners.get(b.0).map(String::as_str) != Some(b.1)
    {
        return Err("citations multiplied a subject or lost an independent owner".into());
    }
    Ok(())
}

#[test]
fn script_edits_have_one_language_or_stay_unresolved() -> Checked<()> {
    let edit = |file: &str| format!("--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-old\n+new\n");
    let js = edit("src/utils.js");
    let ts = edit("src/utils.ts");
    let git = |file: &str| format!("diff --git a/{file} b/{file}\n{}", edit(file));
    let git_ts = git("src/utils.ts");
    let mode_only = "diff --git a/src/run.js b/src/run.js\nold mode 100644\nnew mode 100755\n";
    let empty_file = "diff --git a/src/empty.js b/src/empty.js\nnew file mode 100644\n";
    let header_only = "--- a/src/utils.js\n+++ b/src/utils.js\n".to_string();
    let renamed = js.replace("+++ b/src/utils.js", "+++ b/src/moved.js");
    let added = "--- /dev/null\n+++ b/src/new.js\n@@ -0,0 +1 @@\n+new\n".to_string();
    let deleted = "--- a/src/old.js\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n".to_string();
    for (patch, expected) in [
        (js.clone(), "javascript"),
        (format!("{js}{}", edit("test/utils.cjs")), "javascript"),
        (format!("{ts}{}", edit("src/view.tsx")), "typescript"),
        (format!("{ts}{js}"), UNKNOWN),
        (format!("{js}{ts}"), UNKNOWN),
        (format!("{js}{}", edit("README.md")), UNKNOWN),
        (js.replace("@@ -1 +1 @@", "@@ -1 +1,2 @@"), UNKNOWN),
        (String::new(), UNKNOWN),
        (header_only, UNKNOWN),
        (renamed, UNKNOWN),
        (added, "javascript"),
        (js.replace("-old\n+new\n", " same\n"), UNKNOWN),
        (deleted, UNKNOWN),
        (format!("{}{js}", edit("src/types.d.ts")), UNKNOWN),
        (format!("{git_ts}{}", git("src/view.tsx")), "typescript"),
        (format!("{mode_only}{git_ts}"), UNKNOWN),
        (format!("{git_ts}{mode_only}"), UNKNOWN),
        (format!("{empty_file}{git_ts}"), UNKNOWN),
        (format!("{git_ts}{empty_file}"), UNKNOWN),
    ] {
        if fixtures::script_language(&patch) != expected {
            return Err(format!("expected {expected} for patch {patch:?}"));
        }
    }
    Ok(())
}

#[test]
fn absent_moved_duplicate_and_noncanonical_paths_have_distinct_stable_errors() -> Checked<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut collector = Collector::new(root);
    for (path, class) in [
        ("missing-inventory-fixture", "missing or unreadable"),
        ("src/moved-main.rs", "missing or unreadable"),
        ("../Cargo.toml", "unsafe"),
        ("/absolute", "unsafe"),
        (concat!("C:", "/absolute"), "unsafe"),
        (r"src\main.rs", "unsafe"),
        ("./Cargo.toml", "unsafe"),
        ("src//main.rs", "unsafe"),
        ("src/line\nbreak", "unsafe"),
    ] {
        let expected = format!(
            "{class} artifact{}: {path}",
            if class == "unsafe" { " path" } else { "" }
        );
        if collector.require(path).err().as_ref() != Some(&expected) {
            return Err(format!("wrong error for {path}"));
        }
    }
    collector.add(example("Cargo.toml", UNKNOWN))?;
    if collector
        .add(example("Cargo.toml", UNKNOWN))
        .err()
        .as_deref()
        != Some("duplicate artifact: Cargo.toml")
    {
        return Err("duplicate physical owner was accepted".into());
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Checked<Self> {
        let root = std::env::temp_dir().join(format!(
            "ripr-inventory-{}",
            crate::tests::unique_temp_suffix()
        ));
        fs::create_dir(&root).map_err(|e| e.to_string())?;
        Ok(Self(root))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn linked_parent_cannot_redirect_inventory_reads() -> Checked<()> {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::create()?;
    let root = scratch.0.as_path();
    let link = root.join("alias");
    symlink(env!("CARGO_MANIFEST_DIR"), &link).map_err(|e| e.to_string())?;
    let result = Collector::new(root).require("alias/Cargo.toml");
    if result.err().as_deref() != Some("symlinked artifact path: alias/Cargo.toml") {
        return Err("linked ancestor bypassed inventory path checks".into());
    }
    Ok(())
}

#[test]
fn regression_modules_require_declared_tests() -> Checked<()> {
    let mentions = r##"
        //! An example: #[test] fn example() {}
        const FIXTURE: &str = r#"#[test] fn data() {}"#;
        fn helper() {}
    "##;
    let declared = "mod nested { #[cfg(test)] #[ test ] fn regression() {} }";
    if retained::declares_test(mentions) || !retained::declares_test(declared) {
        return Err("test discovery confused example text with a declared test".into());
    }
    Ok(())
}

#[test]
fn promotion_inventory_accepts_a_corpus_without_a_split_cases_directory() -> Checked<()> {
    use super::fixtures::promotion;
    use crate::evidence_promotion::EVIDENCE_PROMOTION_HONESTY_CORPUS;

    let scratch = Scratch::create()?;
    let root = scratch.0.join("promotion-no-split");
    let corpus_dir = root.join("fixtures/evidence-promotion-honesty-corpus");
    fs::create_dir_all(&corpus_dir).map_err(|e| e.to_string())?;
    fs::write(
        corpus_dir.join("corpus.json"),
        "{\"cases\":[{\"id\":\"inline\",\"language\":\"rust\",\"tier\":\"honest\",\"vector\":\"repo_exposure\"}]}",
    )
    .map_err(|e| e.to_string())?;
    let mut collector = Collector::new(&root);
    assert!(
        !corpus_dir.join("cases").exists(),
        "split cases/ must stay absent"
    );
    promotion(&mut collector)?;
    assert!(
        collector.contains_artifact(&format!("{EVIDENCE_PROMOTION_HONESTY_CORPUS}#inline")),
        "production promotion must load inline corpus rows without split cases/"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_components_and_nested_subject_links_are_rejected_before_loading() -> Checked<()> {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::create()?;
    let root = &scratch.0;
    fs::create_dir_all(root.join("case/subjects/pkg")).map_err(|e| e.to_string())?;
    symlink("absent", root.join("case/diff.patch")).map_err(|e| e.to_string())?;
    if Collector::new(root).children("case").is_ok() {
        return Err("dangling fixture component accepted".into());
    }
    symlink("..", root.join("case/subjects/pkg/loop")).map_err(|e| e.to_string())?;
    if Collector::new(root).check_tree("case/subjects").is_ok() {
        return Err("recursive link admitted to subject loader".into());
    }
    Ok(())
}

#[test]
fn a_reused_mutant_id_preserves_the_receipt_without_rebinding_it() -> Checked<()> {
    let edit = serde_json::json!({
        "subject":"pkg", "file":"src", "operator_family":"comparison",
        "mutator":"flip", "original":"  x > 0", "mutated":"  x < 0"
    });
    let receipt = serde_json::json!({
        "subject":"pkg", "file":"src", "operator_family":"comparison",
        "mutator":"flip", "original":"x > 0", "mutated":"x < 0",
        "runtime_outcome":"caught", "ripr_classification":"exposed"
    });
    let classify =
        |item: &Value| retained::mutation_receipt(&edit, item, "id", "plan", "receipt", "python");
    let matched = classify(&receipt)?;
    if matched.source != "plan#id"
        || !matches!(
            matched.disposition,
            Disposition::RetainAsLinkedRuntimeEvidence
        )
    {
        return Err("unchanged calibration edit lost its receipt".into());
    }
    for key in [
        "subject",
        "file",
        "operator_family",
        "mutator",
        "original",
        "mutated",
    ] {
        let mut changed = receipt.clone();
        *changed.get_mut(key).ok_or("missing test key")? = Value::from("different");
        let row = classify(&changed)?;
        if row.source != "receipt#id"
            || !matches!(row.disposition, Disposition::RetainAsHistorical)
            || !row.limitation.contains(key)
            || row.runtime_evidence_authority != "caught"
            || row.product_output_authority != "exposed"
            || row.truth_authority != UNKNOWN
        {
            return Err(format!("lost the unlinked historical outcome for {key}"));
        }
    }
    Ok(())
}

#[test]
fn failed_refresh_restores_prior_json_and_cleans_staging() -> Checked<()> {
    let scratch = Scratch::create()?;
    let out = &scratch.0;
    fs::write(out.join("inventory.json"), b"prior").map_err(|e| e.to_string())?;
    fs::create_dir(out.join("inventory.md")).map_err(|e| e.to_string())?;
    if publish::reports(out, b"replacement", "new").is_ok()
        || fs::read(out.join("inventory.json")).map_err(|e| e.to_string())? != b"prior"
        || !out.join("inventory.md").is_dir()
        || out.join(".inventory-stage").exists()
    {
        return Err("failed replacement corrupted existing reports".into());
    }
    fs::remove_dir(out.join("inventory.md")).map_err(|e| e.to_string())?;
    publish::reports(out, b"replacement", "new")?;
    publish::reports(out, b"latest", "refreshed")?;
    if fs::read(out.join("inventory.json")).map_err(|e| e.to_string())? != b"latest"
        || fs::read(out.join("inventory.md")).map_err(|e| e.to_string())? != b"refreshed"
    {
        return Err("refresh published stale content".into());
    }
    Ok(())
}

#[test]
fn second_install_failure_restores_both_reports_after_new_json_was_visible() -> Checked<()> {
    let scratch = Scratch::create()?;
    let out = &scratch.0;
    publish::reports(out, b"prior json", "prior markdown")?;
    let mut saw_json = false;
    let result = publish::with_install(out, b"new json", "new markdown", |staged, final_path| {
        if final_path.ends_with("inventory.md") {
            saw_json = fs::read(out.join("inventory.json"))? == b"new json";
            fs::remove_file(staged)?;
        }
        fs::rename(staged, final_path)
    });
    if result.is_ok()
        || !saw_json
        || fs::read(out.join("inventory.json")).map_err(|e| e.to_string())? != b"prior json"
        || fs::read(out.join("inventory.md")).map_err(|e| e.to_string())? != b"prior markdown"
        || out.join(".inventory-stage").exists()
    {
        return Err("partial install did not restore the prior pair".into());
    }
    Ok(())
}
