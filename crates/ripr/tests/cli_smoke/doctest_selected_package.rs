use super::{ignore_remove_dir_all, run_git, run_ripr, unique_temp_workspace};
use std::{error::Error, fs};

#[test]
fn committed_doc_examples_keep_their_library_import_after_manifest_edits()
-> Result<(), Box<dyn Error>> {
    let root = unique_temp_workspace("doctest-selected-manifest");
    fs::create_dir_all(root.join("nested/src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=['nested']\nresolver='2'\n",
    )?;
    let manifest = root.join("nested/Cargo.toml");
    let enabled = "[package]\nname='inner-package'\nversion='0.1.0'\nedition='2021'\n[lib]\nname='wire'\n[features]\ndefault=['slow']\nslow=[]\n";
    fs::write(&manifest, enabled)?;
    let source = root.join("nested/src/lib.rs");
    let old = "u16::from_be_bytes([bytes[0], bytes[1]])";
    let lib = r#"/// Reads a big-endian value.
///
/// ```
/// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);
/// ```
pub fn read_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
/// ```
/// use wire::read_u16;
/// assert_eq!(read_u16(&[0, 1]), 1);
/// ```
#[cfg(feature = "slow")]
pub fn sample() {}
"#;
    fs::write(&source, lib)?;
    run_git(&root, &["init", "-q"])?;
    run_git(&root, &["config", "user.name", "Fixture"])?;
    run_git(&root, &["config", "user.email", "fixture@example.invalid"])?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "-qm", "base"])?;
    fs::write(
        &source,
        lib.replace(old, "(u16::from(bytes[0]) << 8) | u16::from(bytes[1])"),
    )?;
    run_git(&root, &["commit", "-qam", "change return"])?;

    let check = |base: &str, mode: &str, admits: bool| -> Result<(), Box<dyn Error>> {
        let output = run_ripr(&[
            "check",
            "--root",
            &root.to_string_lossy(),
            "--base",
            base,
            mode,
            "--mode",
            "deep",
            "--json",
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        let mut rows = report["findings"]
            .as_array()
            .ok_or("missing findings")?
            .iter()
            .filter(|row| row["probe"]["family"] == "return_value" && row["probe"]["line"] == 7);
        let row = rows.next().ok_or("missing changed return")?;
        assert!(rows.next().is_none());
        let tests = row["related_tests"]
            .as_array()
            .ok_or("missing related tests")?;
        if admits {
            let mut names = Vec::new();
            for test in tests {
                assert_eq!(test["relation_reason"], "direct_owner_call");
                names.push(test["name"].as_str().ok_or("missing example name")?);
            }
            names.sort_unstable();
            assert_eq!(
                names,
                [
                    "nested/src/lib.rs - read_u16 (line 3)",
                    "nested/src/lib.rs - sample (line 9)"
                ]
            );
            assert_eq!(row["classification"], "exposed");
        } else {
            assert!(tests.is_empty(), "{mode}: {tests:?}");
            assert_eq!(row["classification"], "no_static_path");
        }
        Ok(())
    };
    check("HEAD~1", "--committed", true)?;
    fs::remove_file(&manifest)?;
    check("HEAD~1", "--committed", true)?;
    check("HEAD~1", "--worktree", false)?;
    fs::write(
        &manifest,
        enabled.replace("name='wire'", "name='different'"),
    )?;
    check("HEAD~1", "--committed", true)?;
    check("HEAD~1", "--worktree", false)?;
    fs::write(&manifest, enabled)?;
    check("HEAD~1", "--committed", true)?;
    check("HEAD~1", "--worktree", true)?;
    // Invert the mismatch: a local rename cannot manufacture a committed call.
    fs::write(
        &manifest,
        enabled.replace("name='wire'", "name='different'"),
    )?;
    run_git(&root, &["commit", "-qam", "rename library"])?;
    fs::write(&manifest, enabled)?;
    check("HEAD~2", "--committed", false)?;
    check("HEAD~2", "--worktree", true)?;
    ignore_remove_dir_all(&root);
    Ok(())
}
