//! #20497: the `error_path` finding ID `ripr check` prints for a
//! `return Err(..)` statement names its `error_variant` gap in `ripr repair`.

use super::{
    Fixture, assert_exit, git_commit, init_repo, run_git, run_ripr, stderr_text, stdout_text,
};

const CARGO_TOML: &str =
    "[package]\nname = \"error_return_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
const BASE: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Empty,\n    Odd,\n}\n\npub fn checked(x: &[u8]) -> Result<(), E> {\n    if x.len() % 2 != 0 {\n        return Err(E::Odd);\n    }\n    Ok(())\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn accepts_a_pair() {\n        assert_eq!(checked(&[1, 2]), Ok(()));\n    }\n}\n";
const GUARD: &str = "    if x.is_empty() {\n        return Err(E::Empty);\n    }\n";

fn fixture(label: &str) -> Result<Fixture, String> {
    let fixture = Fixture::dir(label)?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), BASE).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src"])?;
    git_commit(root, "base")?;
    let opening = "pub fn checked(x: &[u8]) -> Result<(), E> {\n";
    let changed = BASE.replacen(opening, &format!("{opening}{GUARD}"), 1);
    assert_ne!(changed, BASE, "the fixture edit must apply");
    std::fs::write(root.join("src/lib.rs"), changed).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "reject an empty slice")?;
    Ok(fixture)
}

/// The `error_path` row check prints for the new `return Err(E::Empty)`.
fn printed_error_path_id(fixture: &Fixture) -> Result<String, String> {
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let check = run_ripr(
        &fixture.root,
        &[
            "check", "--root", &root_arg, "--base", "HEAD~1", "--quiet", "--format", "agent",
        ],
    )?;
    let stdout = stdout_text(&check);
    let row = stdout
        .lines()
        .find(|line| line.contains("|return Err(E::Empty)|") && line.contains(":error_path:"))
        .ok_or_else(|| {
            format!("check must print an error_path row on the new return:\n{stdout}")
        })?;
    let id = row
        .split('|')
        .find_map(|field| field.strip_prefix("id="))
        .ok_or_else(|| format!("the row must carry its id: {row}"))?;
    Ok(id.to_string())
}

#[test]
fn repair_resolves_the_error_path_id_check_prints_for_a_return_statement() -> Result<(), String> {
    let fixture = fixture("error-return-probe-id")?;
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let id = printed_error_path_id(&fixture)?;

    let repair = run_ripr(&fixture.root, &["repair", &id, "--root", &root_arg])?;
    let stderr = stderr_text(&repair);
    assert!(
        !stderr.contains("names no gap") && !stderr.contains("item_names_no_seam"),
        "a finding ID check printed on this tree must resolve to its gap:\n{stderr}"
    );
    assert!(
        !stderr.contains("stale"),
        "a fresh finding ID is not stale:\n{stderr}"
    );

    // Control: an ID no seam re-mints is still refused, with nothing started.
    let unknown = format!("{}0000", &id[..id.len() - 4]);
    assert_ne!(unknown, id);
    let refused = run_ripr(&fixture.root, &["repair", &unknown, "--root", &root_arg])?;
    assert_exit(&refused, 3, "repair with an ID no gap carries");
    let refused_stderr = stderr_text(&refused);
    assert!(
        refused_stderr.contains("names no gap") && refused_stderr.contains("item_names_no_seam"),
        "an unknown finding ID keeps its refusal:\n{refused_stderr}"
    );
    Ok(())
}
