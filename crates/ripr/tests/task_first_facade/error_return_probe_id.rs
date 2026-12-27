//! #20497: the `error_path` finding ID `ripr check` prints for a
//! `return Err(..)` statement names its `error_variant` gap in `ripr repair`.

use super::{
    Fixture, assert_exit, git_commit, init_repo, run_git, run_ripr, stderr_text, stdout_text,
};

const CARGO_TOML: &str =
    "[package]\nname = \"error_return_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
const BASE: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Empty,\n    Odd,\n}\n\npub fn checked(x: &[u8]) -> Result<(), E> {\n    if x.len() % 2 != 0 {\n        return Err(E::Odd);\n    }\n    Ok(())\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn accepts_a_pair() {\n        assert_eq!(checked(&[1, 2]), Ok(()));\n    }\n}\n";
/// The same new error, returned from a closure: check mints this ID from
/// `Err(E::Empty)`, not from the statement.
const CLOSURE_GUARD: &str = "    let non_empty = |y: &[u8]| {\n        if y.is_empty() {\n            return Err(E::Empty);\n        }\n        Ok(())\n    };\n    non_empty(x)?;\n";
const GUARD: &str = "    if x.is_empty() {\n        return Err(E::Empty);\n    }\n";

fn fixture(label: &str, guard: &str) -> Result<Fixture, String> {
    let fixture = Fixture::dir(label)?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), BASE).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src"])?;
    git_commit(root, "base")?;
    let opening = "pub fn checked(x: &[u8]) -> Result<(), E> {\n";
    let changed = BASE.replacen(opening, &format!("{opening}{guard}"), 1);
    assert_ne!(changed, BASE, "the fixture edit must apply");
    std::fs::write(root.join("src/lib.rs"), changed).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "reject an empty slice")?;
    Ok(fixture)
}

/// The ID of the `error_path` finding check prints for `expression`. JSON lists
/// every finding; the agent format can fold this one into its `return_value`
/// twin on the same line.
fn printed_error_path_id(fixture: &Fixture, expression: &str) -> Result<String, String> {
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let check = run_ripr(
        &fixture.root,
        &[
            "check", "--root", &root_arg, "--base", "HEAD~1", "--quiet", "--format", "json",
        ],
    )?;
    let stdout = stdout_text(&check);
    let report: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|e| format!("check JSON: {e}\n{stdout}"))?;
    report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["probe"]["expression"] == expression)
        .filter_map(|finding| finding["id"].as_str())
        .find(|id| id.contains(":error_path:"))
        .map(str::to_string)
        .ok_or_else(|| {
            format!("check must print an error_path finding for `{expression}`:\n{stdout}")
        })
}

#[test]
fn repair_resolves_the_error_path_id_check_prints_for_a_return_statement() -> Result<(), String> {
    let fixture = fixture("error-return-probe-id", GUARD)?;
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let id = printed_error_path_id(&fixture, "return Err(E::Empty)")?;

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

/// The closure control: main resolved this ID before #20497, and the
/// statement form must not displace it.
#[test]
fn repair_resolves_the_error_path_id_check_prints_for_a_return_in_a_closure() -> Result<(), String>
{
    let fixture = fixture("error-return-closure-probe-id", CLOSURE_GUARD)?;
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let id = printed_error_path_id(&fixture, "Err(E::Empty)")?;

    let repair = run_ripr(&fixture.root, &["repair", &id, "--root", &root_arg])?;
    let stderr = stderr_text(&repair);
    assert!(
        !stderr.contains("names no gap")
            && !stderr.contains("item_names_no_seam")
            && !stderr.contains("stale"),
        "a finding ID check printed on this tree must resolve to its gap:\n{stderr}"
    );
    Ok(())
}

/// The changed return sits in macro arguments, where it has no gap of its own.
/// Its ID must not start a repair on the identical return below, which the
/// diff did not touch.
#[test]
fn repair_refuses_an_id_whose_only_match_is_an_unchanged_return() -> Result<(), String> {
    let body = |changed: &str, x: &str| {
        format!(
            "    println!(\"{{}}\", if x.len() == 2 {{\n        return Err({changed})\n    }} else {{ x.len() }});\n    if {x} {{\n        return Err(E::Empty);\n    }}\n"
        )
    };
    let guard = body("E::Odd", "x.is_empty()");
    let fixture = fixture("error-return-unchanged-twin", &guard)?;
    let root = &fixture.root;
    let path = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let edited = source.replacen(&guard, &body("E::Empty", "x.is_empty()"), 1);
    assert_ne!(edited, source, "the fixture edit must apply");
    std::fs::write(&path, edited).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "return another error from the macro arguments")?;

    let root_arg = root.to_string_lossy().into_owned();
    let id = printed_error_path_id(&fixture, "return Err(E::Empty)")?;
    let repair = run_ripr(root, &["repair", &id, "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with an ID of a line that has no gap");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("names no gap") && stderr.contains("item_names_no_seam"),
        "the ID must not name the unchanged return:\n{stderr}"
    );
    Ok(())
}

/// `repair` reads the diff a bare check reads. An ID from `check --base` can
/// name a line an earlier commit changed, so a later commit to other code in
/// the same file must not make that ID stale.
#[test]
fn repair_keeps_an_id_from_a_wider_base_when_the_last_commit_edits_the_same_file()
-> Result<(), String> {
    let fixture = fixture("error-return-wider-base", GUARD)?;
    let root = &fixture.root;
    let id = printed_error_path_id(&fixture, "return Err(E::Empty)")?;
    let path = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let edited = source.replacen("x.len() % 2 != 0", "x.len() % 2 == 1", 1);
    assert_ne!(edited, source, "the fixture edit must apply");
    std::fs::write(&path, edited).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "spell the parity check another way")?;

    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", &id, "--root", &root_arg])?;
    let stderr = stderr_text(&repair);
    assert!(
        !stderr.contains("names no gap") && !stderr.contains("item_names_no_seam"),
        "an ID of a line an earlier commit changed must still name its gap:\n{stderr}"
    );
    Ok(())
}
