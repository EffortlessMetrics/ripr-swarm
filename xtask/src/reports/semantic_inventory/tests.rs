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
fn absent_moved_duplicate_and_noncanonical_paths_have_distinct_stable_errors() -> Checked<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut collector = Collector::new(root);
    for (path, class) in [
        ("missing-inventory-fixture", "missing or unreadable"),
        ("src/moved-main.rs", "missing or unreadable"),
        ("../Cargo.toml", "unsafe"),
        ("/absolute", "unsafe"),
        ("C:/absolute", "unsafe"),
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

#[cfg(unix)]
#[test]
fn linked_parent_cannot_redirect_inventory_reads() -> Checked<()> {
    use std::os::unix::fs::symlink;
    let root = std::env::temp_dir().join(format!("ripr-inventory-link-{}", std::process::id()));
    fs::create_dir(&root).map_err(|e| e.to_string())?;
    let link = root.join("alias");
    symlink(env!("CARGO_MANIFEST_DIR"), &link).map_err(|e| e.to_string())?;
    let result = Collector::new(&root).require("alias/Cargo.toml");
    fs::remove_file(link).map_err(|e| e.to_string())?;
    fs::remove_dir(root).map_err(|e| e.to_string())?;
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
