//! Changed files `.gitattributes` marks `linguist-generated` or
//! `linguist-vendored` are left out of `ripr check` as requested scope, the
//! same way GitHub collapses them in a pull request. Each case is a real Git
//! repository read through `check_workspace`.

#[path = "common/fixture_git.rs"]
mod fixture_git;

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TempRepo {
    /// A crate with two modules, `src/proto.rs` and `src/price.rs`, both
    /// committed as `x + 1` and then changed to `x + 2` in a second commit.
    /// `attributes` is the committed `.gitattributes`.
    fn create(attributes: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-linguist-attributes-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|error| error.to_string())?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"linguist-scope\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        repo.write("src/lib.rs", "pub mod price;\npub mod proto;\n")?;
        repo.write("src/proto.rs", "pub fn encode(x: u32) -> u32 { x + 1 }\n")?;
        repo.write("src/price.rs", "pub fn total(x: u32) -> u32 { x + 1 }\n")?;
        repo.write(".gitattributes", attributes)?;
        repo.git(&["init", "-q"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        repo.git(&["add", "."])?;
        repo.git(&["commit", "-q", "-m", "before"])?;
        repo.write("src/proto.rs", "pub fn encode(x: u32) -> u32 { x + 2 }\n")?;
        repo.write("src/price.rs", "pub fn total(x: u32) -> u32 { x + 2 }\n")?;
        repo.git(&["commit", "-q", "-a", "-m", "after"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let mut full = vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ];
        full.extend_from_slice(args);
        fixture_git::fixture_git_ok(&self.root, &full)
    }

    /// Files with a finding, and the rendered JSON, for `HEAD~1...HEAD`.
    fn check(&self) -> Result<(Vec<String>, String), String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: Some("HEAD~1".to_string()),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        })?;
        let mut files = output
            .findings
            .iter()
            .map(|finding| {
                let file = &finding.probe.location.file;
                file.strip_prefix(&self.root)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .trim_start_matches("./")
                    .to_string()
            })
            .collect::<Vec<_>>();
        files.sort();
        files.dedup();
        let json = render_check(&output, &OutputFormat::Json)?;
        Ok((files, json))
    }
}

#[test]
fn a_linguist_generated_file_has_no_finding_and_is_named_as_requested_scope() -> Result<(), String>
{
    let repo = TempRepo::create("src/proto.rs linguist-generated\n")?;
    let (files, json) = repo.check()?;

    assert_eq!(files, vec!["src/price.rs".to_string()]);
    assert!(
        json.contains("marked generated or vendored in .gitattributes: src/proto.rs"),
        "the exclusion is named: {json}"
    );
    assert!(
        json.contains("requested_scope_excluded"),
        "the exclusion is requested scope, not skipped coverage: {json}"
    );
    Ok(())
}

#[test]
fn linguist_vendored_and_value_true_also_exclude() -> Result<(), String> {
    let repo =
        TempRepo::create("src/proto.rs linguist-vendored\nsrc/price.rs linguist-generated=true\n")?;
    let (files, json) = repo.check()?;

    assert!(
        files.is_empty(),
        "both marked files are excluded: {files:?}"
    );
    assert!(json.contains("2 changed file(s) are marked generated or vendored"));
    Ok(())
}

#[test]
fn an_unset_or_false_mark_keeps_the_file_analyzed() -> Result<(), String> {
    let repo = TempRepo::create(
        "src/*.rs linguist-generated\nsrc/proto.rs -linguist-generated\nsrc/price.rs linguist-generated=false\n",
    )?;
    let (files, json) = repo.check()?;

    assert_eq!(
        files,
        vec!["src/price.rs".to_string(), "src/proto.rs".to_string()]
    );
    assert!(!json.contains(".gitattributes"), "no scope note: {json}");
    Ok(())
}

#[test]
fn an_uncommitted_gitattributes_edit_cannot_hide_a_committed_change() -> Result<(), String> {
    let repo = TempRepo::create("")?;
    repo.write(".gitattributes", "* linguist-generated\n")?;
    let (files, _) = repo.check()?;

    assert_eq!(
        files,
        vec!["src/price.rs".to_string(), "src/proto.rs".to_string()],
        "a committed-history check reads attributes from HEAD"
    );
    Ok(())
}

/// #20768: a change to generated files only was called an input without file
/// changes, with advice about a `--diff` path nobody passed.
#[test]
fn a_change_to_marked_files_only_is_not_called_an_empty_input() -> Result<(), String> {
    let check = |attributes: &str| -> Result<(String, String), String> {
        let repo = TempRepo::create(attributes)?;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--base", "HEAD~1", "--root"])
            .arg(&repo.root)
            .output()
            .map_err(|error| error.to_string())?;
        assert!(output.status.success(), "{output:?}");
        Ok((
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    };
    let (stdout, stderr) = check("src/*.rs linguist-generated\n")?;
    assert!(!stderr.contains("no parseable file changes"), "{stderr}");
    assert!(!stderr.contains("--diff"), "{stderr}");
    for expected in [
        "2 changed file(s) are marked generated or vendored in .gitattributes",
        "Safe next action: the changed files named in the scope note above were left out",
    ] {
        assert!(stdout.contains(expected), "{expected}: {stdout}");
    }
    assert!(!stdout.contains("no changed tracked files"), "{stdout}");
    // One marked file beside an analyzed one keeps the normal report.
    let (stdout, _) = check("src/proto.rs linguist-generated\n")?;
    assert!(stdout.contains("src/price.rs"), "{stdout}");
    assert!(!stdout.contains("were left out of this check"), "{stdout}");
    Ok(())
}
