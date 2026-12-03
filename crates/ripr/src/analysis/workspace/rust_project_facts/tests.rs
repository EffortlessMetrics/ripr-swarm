use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ripr-project-facts-{label}-{nanos}"))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("mkdir {parent:?}: {error}"))?;
    }
    fs::write(path, contents).map_err(|error| format!("write {path:?}: {error}"))
}

#[test]
fn single_package_projects_production_and_integration_test_rows() -> Result<(), String> {
    let dir = unique_dir("single");
    fs::create_dir_all(&dir).map_err(|error| format!("{error}"))?;
    write(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"solo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&dir.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n")?;
    write(
        &dir.join("tests/smoke.rs"),
        "#[test]\nfn smoke() { assert_eq!(solo::value(), 1); }\n",
    )?;
    let config = RiprConfig::default();
    let facts = project_rust_cargo_facts(&dir, &config)?;
    assert_eq!(facts.language, "rust");
    assert!(
        facts
            .source_units
            .iter()
            .any(|unit| unit.path == "src/lib.rs" && unit.role == CanonicalSourceRole::Production)
    );
    assert!(
        facts.source_units.iter().any(|unit| {
            unit.path == "tests/smoke.rs" && unit.role == CanonicalSourceRole::Test
        })
    );
    assert_eq!(facts.repository_root_cwd, ".");
    assert!(
        facts
            .test_environments
            .iter()
            .any(|env| env.required_cwd == "." && env.runner == "cargo")
    );
    assert_ne!(facts.semantic_digest, "");
    Ok(())
}

#[test]
fn workspace_member_test_cwd_stays_package_local() -> Result<(), String> {
    let dir = unique_dir("workspace");
    fs::create_dir_all(&dir).map_err(|error| format!("{error}"))?;
    write(
        &dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
    )?;
    write(
        &dir.join("crates/a/Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &dir.join("crates/a/src/lib.rs"),
        "pub fn a() -> i32 { 1 }\n",
    )?;
    write(
        &dir.join("crates/a/tests/it.rs"),
        "#[test]\nfn it_works() { assert_eq!(a::a(), 1); }\n",
    )?;
    let facts = project_rust_cargo_facts(&dir, &RiprConfig::default())?;
    let member_env = facts
        .test_environments
        .iter()
        .find(|env| env.package_root == "crates/a")
        .ok_or("missing member test environment")?;
    assert_eq!(member_env.required_cwd, "crates/a");
    assert_ne!(member_env.required_cwd, facts.repository_root_cwd);
    Ok(())
}

#[test]
fn example_and_build_script_roles_project_honestly() -> Result<(), String> {
    let dir = unique_dir("example-build");
    fs::create_dir_all(&dir).map_err(|error| format!("{error}"))?;
    write(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&dir.join("src/lib.rs"), "pub fn demo() -> i32 { 0 }\n")?;
    write(
        &dir.join("examples/sample.rs"),
        "fn main() { let _ = demo::demo(); }\n",
    )?;
    write(
        &dir.join("build.rs"),
        "fn main() { println!(\"cargo:rerun-if-changed=build.rs\"); }\n",
    )?;
    let facts = project_rust_cargo_facts(&dir, &RiprConfig::default())?;
    assert!(facts.source_units.iter().any(|unit| {
        unit.path == "examples/sample.rs" && unit.role == CanonicalSourceRole::Example
    }));
    assert!(
        facts
            .source_units
            .iter()
            .any(|unit| { unit.path == "build.rs" && unit.role == CanonicalSourceRole::Fixture })
    );
    Ok(())
}

#[test]
fn lockfile_input_key_appears_only_when_lock_present() -> Result<(), String> {
    let dir = unique_dir("lock");
    fs::create_dir_all(&dir).map_err(|error| format!("{error}"))?;
    write(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"locky\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&dir.join("src/lib.rs"), "pub fn locky() -> i32 { 0 }\n")?;
    let without = project_rust_cargo_facts(&dir, &RiprConfig::default())?;
    assert!(!without.currentness.input_keys.contains(INPUT_LOCKFILE));
    write(&dir.join("Cargo.lock"), "# stub lock for projection test\n")?;
    let with = project_rust_cargo_facts(&dir, &RiprConfig::default())?;
    assert!(with.currentness.input_keys.contains(INPUT_LOCKFILE));
    Ok(())
}

#[test]
fn excluded_workspace_member_stays_out_of_package_ids() -> Result<(), String> {
    let dir = unique_dir("excluded");
    fs::create_dir_all(&dir).map_err(|error| format!("{error}"))?;
    write(
        &dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"keep\"]\nexclude = [\"drop\"]\nresolver = \"2\"\n",
    )?;
    write(
        &dir.join("keep/Cargo.toml"),
        "[package]\nname = \"keep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&dir.join("keep/src/lib.rs"), "pub fn keep() -> i32 { 1 }\n")?;
    write(
        &dir.join("drop/Cargo.toml"),
        "[package]\nname = \"drop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &dir.join("drop/src/lib.rs"),
        "pub fn drop_value() -> i32 { 0 }\n",
    )?;
    let facts = project_rust_cargo_facts(&dir, &RiprConfig::default())?;
    assert!(facts.package_ids.iter().all(|id| id != "drop"));
    assert!(
        !facts
            .source_units
            .iter()
            .any(|unit| unit.path.starts_with("drop/"))
    );
    Ok(())
}

#[test]
fn portable_digest_matches_across_relocated_checkout_roots() -> Result<(), String> {
    let left = unique_dir("reloc-left");
    let right = unique_dir("reloc-right");
    for dir in [&left, &right] {
        fs::create_dir_all(dir).map_err(|error| format!("{error}"))?;
        write(
            &dir.join("Cargo.toml"),
            "[package]\nname = \"reloc\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(&dir.join("src/lib.rs"), "pub fn reloc() -> i32 { 7 }\n")?;
    }
    let left_facts = project_rust_cargo_facts(&left, &RiprConfig::default())?;
    let right_facts = project_rust_cargo_facts(&right, &RiprConfig::default())?;
    assert_eq!(
        left_facts.repository_identity,
        right_facts.repository_identity
    );
    assert_eq!(left_facts.semantic_digest, right_facts.semantic_digest);
    Ok(())
}
