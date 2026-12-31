//! #14152: the default `ripr check` screen never points at a note that is
//! not there.
//!
//! A changed language with no analyzer prints one plain `Not analyzed:` line.
//! For a preview language (Python, TypeScript) a `Note:` follows with the
//! `ripr.toml` block to add, and the line points at it. Rust switched off in
//! `[languages]` has no such note, so the line used to say "(see the note
//! below)" above nothing, while the agent, GitHub and `human-full` formats
//! all printed the recovery. It now prints the producer's own recovery.
//!
//! Every case here needs a preview-language adapter in the binary, so the
//! file is empty in a build without them.

#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"np\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const OLD_RUST: &str = "pub fn over(qty: u32) -> bool {\n    qty > 10\n}\n";
const NEW_RUST: &str = "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}\n";
const OLD_PYTHON: &str = "def over(qty):\n    return qty > 10\n";
const NEW_PYTHON: &str = "def over(qty):\n    return qty >= 10\n";

const POINTER: &str = "(see the note below)";
const RUST_FIX: &str = "  Fix: The effective [languages].enabled set is [\"typescript\"], which excludes rust; add \"rust\" to [languages].enabled in ripr.toml and re-run the analysis.";
const PYTHON_NOTE: &str = "Note: this diff contains 1 Python file.";
/// The hint for a `ripr.toml` that already lists `enabled = ["python"]`.
const APPEND_TS_HINT: &str = "To enable, append \"typescript\" to the existing `languages.enabled` array in the configuration listed above.";

struct Repo(PathBuf);

impl Repo {
    /// A committed base with one Rust and one Python source file.
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-note-pointer-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        std::fs::create_dir_all(repo.0.join("src")).map_err(|e| e.to_string())?;
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", OLD_RUST)?;
        repo.write("over.py", OLD_PYTHON)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Commits the working tree as the change and returns the default human
    /// `check` screen (stdout) for that commit.
    fn check_change(&self) -> Result<String, String> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "--no-gpg-sign", "-m", "change"])?;
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .env("RIPR_QUIET", "1")
            .args(["check", "--base", "HEAD~1"])
            .output()
            .map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.code() != Some(0) {
            return Err(format!(
                "check must complete: {:?}\n{stdout}\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(stdout)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

fn require(text: &str, needle: &str, wanted: bool) -> Result<(), String> {
    if text.contains(needle) == wanted {
        Ok(())
    } else {
        Err(format!(
            "expected contains({needle:?}) == {wanted} in:\n{text}"
        ))
    }
}

/// Every pointer line must have a `Note:` somewhere after it.
fn require_no_dangling_pointer(text: &str) -> Result<(), String> {
    match text.rfind(POINTER) {
        Some(at) if !text[at..].contains("\nNote: ") => {
            Err(format!("a pointer has no note after it:\n{text}"))
        }
        _ => Ok(()),
    }
}

#[test]
fn rust_switched_off_prints_its_recovery_instead_of_a_pointer() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    repo.write("src/lib.rs", NEW_RUST)?;
    let screen = repo.check_change()?;
    require(&screen, "analysis incomplete", true)?;
    require(
        &screen,
        "  Not analyzed: 1 changed file(s) in a language ripr is not set up to analyze.\n",
        true,
    )?;
    require(&screen, RUST_FIX, true)?;
    require(&screen, POINTER, false)?;
    // The bounded screen still keeps the schema tokens out.
    require(&screen, "language_adapter_unavailable", false)?;
    require_no_dangling_pointer(&screen)
}

/// A `ripr.toml` written only to tune another setting has no language list,
/// so the Python this root detects stays enabled: adding the file must not
/// silently narrow what `ripr check` analyzed with no file. The explicit
/// Rust-only list is the alternate that still switches Python off.
#[test]
fn a_config_without_a_language_list_keeps_detected_python() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write(
        "ripr.toml",
        "[severity.findings]\nweakly_exposed = \"note\"\n",
    )?;
    repo.write("over.py", NEW_PYTHON)?;
    let screen = repo.check_change()?;
    require(&screen, "Changed file(s) by language: python = 1\n", true)?;
    require(&screen, "1 changed behavior checked", true)?;
    require(&screen, "  Not analyzed: ", false)?;
    require(&screen, PYTHON_NOTE, false)?;

    let explicit = Repo::create()?;
    explicit.write(
        "ripr.toml",
        "[severity.findings]\nweakly_exposed = \"note\"\n\n[languages]\nenabled = [\"rust\"]\n",
    )?;
    explicit.write("over.py", NEW_PYTHON)?;
    let screen = explicit.check_change()?;
    require(&screen, "0 changed behaviors checked", true)?;
    require(&screen, PYTHON_NOTE, true)
}

/// #17738: with no marker file and no root source, Python below root `test/`
/// (singular) enables the preview as `tests/` does. A directory that only
/// starts with the same letters does not.
#[test]
fn python_below_a_singular_test_directory_enables_the_preview() -> Result<(), String> {
    for (directory, enabled) in [("test", true), ("testing", false)] {
        let repo = Repo::create()?;
        repo.git(&["rm", "-q", "over.py"])?;
        for name in ["pkg", directory] {
            std::fs::create_dir(repo.0.join(name)).map_err(|e| e.to_string())?;
        }
        repo.write("pkg/over.py", OLD_PYTHON)?;
        repo.write(
            &format!("{directory}/test_over.py"),
            "from pkg.over import over\n\n\ndef test_over():\n    assert over(11)\n",
        )?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "layout"])?;
        repo.write("pkg/over.py", NEW_PYTHON)?;
        let screen = repo.check_change()?;
        require(&screen, "Changed file(s) by language: python = 1\n", true)?;
        require(&screen, "1 changed behavior checked", enabled)?;
        require(&screen, PYTHON_NOTE, !enabled)?;
    }
    Ok(())
}

#[test]
fn a_preview_language_keeps_the_pointer_and_its_note() -> Result<(), String> {
    let repo = Repo::create()?;
    // A root-level Python file now auto-enables Python (#13342); an explicit
    // Rust-only opt-in keeps Python a preview language that is not enabled.
    repo.write("ripr.toml", "[languages]\nenabled = [\"rust\"]\n")?;
    repo.write("over.py", NEW_PYTHON)?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "  Not analyzed: 1 changed Python file, a language ripr is not set up to analyze (see the note below).\n",
        true,
    )?;
    require(&screen, PYTHON_NOTE, true)?;
    require(&screen, "  Fix: ", false)?;
    require_no_dangling_pointer(&screen)
}

#[test]
fn a_mixed_diff_points_only_the_preview_language_at_the_note() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    repo.write("src/lib.rs", NEW_RUST)?;
    repo.write("over.py", NEW_PYTHON)?;
    let screen = repo.check_change()?;
    require(&screen, RUST_FIX, true)?;
    require(&screen, PYTHON_NOTE, true)?;
    if screen.matches(POINTER).count() != 1 {
        return Err(format!(
            "exactly the Python limitation points at the note:\n{screen}"
        ));
    }
    require_no_dangling_pointer(&screen)
}

const OLD_TS: &str = "export function over(qty: number) { return qty > 10; }\n";
const NEW_TS: &str = "export function over(qty: number) { return qty >= 10; }\n";

/// #15288: two preview languages off print one line naming both and one
/// snippet that enables both, not one anonymous line and one conflicting
/// snippet per language.
#[test]
fn two_preview_languages_off_get_named_lines_and_one_combined_snippet() -> Result<(), String> {
    let repo = Repo::create()?;
    let before = "[languages]\nenabled = [\"rust\"]\n[reports]\nmax_related_tests = 3\n";
    repo.write("ripr.toml", before)?;
    repo.write("web.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("over.py", NEW_PYTHON)?;
    repo.write("web.ts", NEW_TS)?;
    repo.write("src/lib.rs", NEW_RUST)?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "  Not analyzed: 1 changed TypeScript file and 1 changed Python file, languages ripr is not set up to analyze (see the notes below).\n",
        true,
    )?;
    if screen.matches("Not analyzed:").count() != 1 {
        return Err(format!("one Not analyzed line expected:\n{screen}"));
    }
    require(
        &screen,
        "To enable, append \"typescript\", \"python\" to the existing `languages.enabled` array",
        true,
    )?;
    if screen.matches("To enable,").count() != 1 {
        return Err(format!("one combined snippet expected:\n{screen}"));
    }
    let after = apply_additions_and_check(&repo, &screen, before, "\"rust\"")?;
    require(
        &after,
        "1 TypeScript file analyzed under preview support",
        true,
    )?;
    require(&after, "1 Python file analyzed under preview support", true)?;
    require(&after, "To enable,", false)
}

/// A mixed repository keeps its crate under `backend/`, so the root has no
/// Rust marker. Its Rust change is analyzed, and the snippet that turns
/// TypeScript on must keep `rust`: pasted without it, the next run would report
/// the Rust file as not analyzed.
#[test]
fn the_snippet_keeps_rust_for_a_crate_nested_below_the_root() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "-r", "Cargo.toml", "src", "over.py"])?;
    for dir in ["backend/src", "web"] {
        std::fs::create_dir_all(repo.0.join(dir)).map_err(|e| e.to_string())?;
    }
    repo.write("backend/Cargo.toml", CARGO_TOML)?;
    repo.write("backend/src/lib.rs", OLD_RUST)?;
    repo.write("web/package.json", "{\"name\": \"web\"}\n")?;
    repo.write("web/over.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "nested"])?;
    repo.write("backend/src/lib.rs", NEW_RUST)?;
    repo.write("web/over.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    // The premise: Rust was analyzed, TypeScript was not.
    require(&screen, "backend/src/lib.rs:2", true)?;
    require(&screen, "Note: this diff contains 1 TypeScript file.", true)?;
    require(
        &screen,
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
        true,
    )?;
    // `ripr doctor` prints the same list for the same root.
    let doctor = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .arg("doctor")
        .output()
        .map_err(|e| e.to_string())?;
    require(
        &String::from_utf8_lossy(&doctor.stdout),
        "Set `enabled = [\"rust\", \"typescript\"]` under `[languages]`",
        true,
    )
}

/// #22768: TypeScript is on here because of `tsconfig.json`, and the diff
/// changes only a Python file. The list to paste replaces that detection, so
/// it must name TypeScript too, on the `check` screen and in the message
/// `ripr repair` prints.
#[test]
fn the_snippet_keeps_a_detected_language_the_diff_does_not_touch() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "-r", "Cargo.toml", "src", "over.py"])?;
    for dir in ["src", "tools"] {
        std::fs::create_dir_all(repo.0.join(dir)).map_err(|e| e.to_string())?;
    }
    repo.write("tsconfig.json", "{}\n")?;
    repo.write("src/over.ts", OLD_TS)?;
    repo.write("tools/over.py", OLD_PYTHON)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "web"])?;
    repo.write("tools/over.py", NEW_PYTHON)?;
    let list = "[languages]\nenabled = [\"typescript\", \"python\"]\n";
    let repair = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .env("RIPR_QUIET", "1")
        .args(["repair", "--root", "."])
        .output()
        .map_err(|e| e.to_string())?;
    let repair_text = format!(
        "{}{}\n",
        String::from_utf8_lossy(&repair.stdout),
        String::from_utf8_lossy(&repair.stderr).trim_end()
    );
    require(&repair_text, list, true)?;
    let screen = repo.check_change()?;
    require(&screen, PYTHON_NOTE, true)?;
    require(&screen, list, true)?;
    // Pasted as printed, the next change to the TypeScript file is read.
    repo.write("ripr.toml", list)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "config"])?;
    repo.write("src/over.ts", NEW_TS)?;
    let after = repo.check_change()?;
    require(&after, "src/over.ts:1", true)?;
    require(&after, "Not analyzed", false)
}

/// #15989: a `ripr.toml` that enables only Python is the list being
/// replaced. The snippet for the TypeScript file keeps `python`, which this
/// diff does not touch, and does not put back the `rust` the list leaves
/// out, although the root has a `Cargo.toml`. `ripr doctor` agrees.
#[test]
fn the_snippet_starts_from_an_explicit_language_list() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    repo.write("web.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("web.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    require(&screen, APPEND_TS_HINT, true)?;
    require(&screen, "\"rust\"", false)?;
    let doctor = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .arg("doctor")
        .output()
        .map_err(|e| e.to_string())?;
    require(
        &String::from_utf8_lossy(&doctor.stdout),
        "Set `enabled = [\"python\", \"typescript\"]` under `[languages]`",
        true,
    )
}

/// A candidate-tree check runs under the candidate's configuration, so its
/// snippet starts from the candidate's list. The checkout already enables TypeScript, so using its
/// uncommitted config would incorrectly suppress the candidate's hint.
#[test]
fn a_candidate_tree_snippet_starts_from_the_candidate_list() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    repo.write("web.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("web.ts", NEW_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "change"])?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    let tree = Command::new("git")
        .current_dir(&repo.0)
        .args(["rev-parse", "HEAD^{tree}"])
        .output()
        .map_err(|e| e.to_string())?;
    let tree = String::from_utf8_lossy(&tree.stdout).trim().to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .env("RIPR_QUIET", "1")
        .args([
            "check",
            "--candidate-tree",
            &tree,
            "--candidate-base",
            "HEAD~1",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    let screen = String::from_utf8_lossy(&output.stdout).into_owned();
    require(&screen, "To enable, append \"typescript\" to the existing `languages.enabled` array in the candidate tree's ripr.toml.", true)
        .map_err(|e| format!("{e}\n{}", String::from_utf8_lossy(&output.stderr)))
}

/// #15989: the hint for an existing `enabled` list is an edit the user can
/// apply to an inline table. After appending the printed item the file
/// validates, its unrelated reports setting survives, and the next
/// check analyzes the TypeScript file while Python stays enabled.
#[test]
fn the_hint_for_an_existing_list_applies_as_printed() -> Result<(), String> {
    let repo = Repo::create()?;
    let before = "languages = { enabled = [\"python\"] }\n[reports]\nmax_related_tests = 3\n";
    repo.write("ripr.toml", before)?;
    repo.write("web.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("web.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    require(&screen, APPEND_TS_HINT, true)?;
    require(&screen, "To enable, add to ripr.toml", false)?;
    require(&screen, "\n[languages]\n", false)?;
    let after = apply_additions_and_check(&repo, &screen, before, "\"python\"")?;
    require(&after, "File: web.ts:1", true)?;
    require(&after, "Language: typescript", true)?;
    let edited = std::fs::read_to_string(repo.0.join("ripr.toml")).map_err(|e| e.to_string())?;
    require(&edited, "[reports]\nmax_related_tests = 3", true)?;
    require(&edited, "enabled = [\"python\", \"typescript\"]", true)?;
    require(&after, "To enable", false)?;
    require(
        &after,
        "TypeScript adapter is preview and not enabled",
        false,
    )?;
    require(&after, "enabled = [\"python\", \"typescript\"]", false)
}

fn apply_additions_and_check(
    repo: &Repo,
    screen: &str,
    before: &str,
    existing: &str,
) -> Result<String, String> {
    let additions = screen
        .split("To enable, append ")
        .nth(1)
        .and_then(|rest| rest.split_once(" to the existing `languages.enabled` array"))
        .map(|(items, _)| items)
        .ok_or_else(|| format!("no additions printed:\n{screen}"))?;
    let edited = before.replace(existing, &format!("{existing}, {additions}"));
    repo.write("ripr.toml", &edited)?;
    validate_and_check(repo)
}

fn validate_and_check(repo: &Repo) -> Result<String, String> {
    let validate = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .args(["config", "validate"])
        .output()
        .map_err(|e| e.to_string())?;
    if !validate.status.success() {
        return Err(format!(
            "the edited ripr.toml must validate:\n{}{}",
            String::from_utf8_lossy(&validate.stdout),
            String::from_utf8_lossy(&validate.stderr)
        ));
    }
    let rerun = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .env("RIPR_QUIET", "1")
        .args(["check", "--base", "HEAD~1"])
        .output()
        .map_err(|e| e.to_string())?;
    let after = String::from_utf8_lossy(&rerun.stdout).into_owned();
    if !rerun.status.success() {
        return Err(format!("check failed: {after}"));
    }
    Ok(after)
}

/// Without an `enabled` list the hint is still a block to add.
#[test]
fn the_hint_without_a_list_is_a_block_to_add() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "over.py"])?;
    std::fs::create_dir(repo.0.join("docs")).map_err(|e| e.to_string())?;
    repo.write("docs/tool.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("docs/tool.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "To enable, add to ripr.toml:\n\n[languages]\nenabled = [\"rust\", \"typescript\"]\n",
        true,
    )
}

/// An adapter-only header leaves the parent table implicit. The printed
/// block must work at EOF, even if the last table configures another feature.
#[test]
fn implicit_languages_parent_accepts_the_printed_block() -> Result<(), String> {
    check_table_edit(
        "[languages.rust]\ngenerated_file_patterns = [\"*.example.rs\"]\n[reports]\nmax_related_tests = 3\n",
        "To enable, add to the configuration listed above:\n\n",
        "[languages]\nenabled",
        false,
    )
}

#[test]
fn dotted_language_keys_accept_the_printed_top_level_assignment() -> Result<(), String> {
    check_table_edit(
        "languages.rust.generated_file_patterns = [\"*.example.rs\"]\n[reports]\nmax_related_tests = 3\n",
        "To enable, add this line at the start of the configuration listed above:\n\n",
        "languages.enabled",
        true,
    )
}

fn check_table_edit(before: &str, hint: &str, key: &str, prepend: bool) -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "over.py"])?;
    repo.write("ripr.toml", before)?;
    std::fs::create_dir_all(repo.0.join("tools/nested")).map_err(|e| e.to_string())?;
    repo.write("tools/nested/tool.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
    repo.write("tools/nested/tool.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    let (_, block) = screen
        .split_once(hint)
        .ok_or_else(|| format!("missing edit:\n{screen}"))?;
    require(block, &format!("{key} = [\"rust\", \"typescript\"]"), true)?;
    let edited = if prepend {
        format!("{block}{before}")
    } else {
        format!("{before}{block}")
    };
    repo.write("ripr.toml", &edited)?;
    let after = validate_and_check(&repo)?;
    require(&after, "File: tools/nested/tool.ts:1", true)?;
    require(&after, "Language: typescript", true)
}

/// #15989: a `[languages]` table written without an `enabled` list is still
/// a table a second header would duplicate. The hint names the line to set,
/// and adding that line under the existing header validates.
#[test]
fn the_hint_for_a_table_without_a_list_is_a_line_to_set() -> Result<(), String> {
    // Every spelling TOML reads as the `languages` table header.
    for before in [
        "[languages] # adapters\n",
        "[ languages ]\n",
        "[\"languages\"]\n",
        "languages = {}\n",
    ] {
        hint_for_bare_table_is_a_line_to_set(before)?;
    }
    Ok(())
}

fn hint_for_bare_table_is_a_line_to_set(before: &str) -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "over.py"])?;
    repo.write("ripr.toml", before)?;
    std::fs::create_dir(repo.0.join("docs")).map_err(|e| e.to_string())?;
    repo.write("docs/tool.ts", OLD_TS)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "ts"])?;
    repo.write("docs/tool.ts", NEW_TS)?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "To enable, set the `enabled` field of `languages` in the configuration listed above:\n\nenabled = [\"rust\", \"typescript\"]\n",
        true,
    )?;
    require(&screen, "To enable, add to ripr.toml", false)?;
    repo.write(
        "ripr.toml",
        &if before.starts_with("languages = {") {
            before.replace("{}", "{ enabled = [\"rust\", \"typescript\"] }")
        } else {
            format!("{before}enabled = [\"rust\", \"typescript\"]\n")
        },
    )?;
    let validate = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .args(["config", "validate"])
        .output()
        .map_err(|e| e.to_string())?;
    if validate.status.success() {
        Ok(())
    } else {
        Err(format!(
            "the edited ripr.toml ({before:?}) must validate:\n{}{}",
            String::from_utf8_lossy(&validate.stdout),
            String::from_utf8_lossy(&validate.stderr)
        ))
    }
}

/// The paragraph that says why detection left an adapter off (#17738).
const DETECTION_REASON: &str = "on by itself when the root has";

/// #17738: with no language list, the note names what detection looked for and
/// did not find. Adding one of the named files turns the adapter on, so the
/// sentence states the rule that decided.
#[test]
fn an_undetected_preview_language_says_what_detection_looked_for() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "over.py"])?;
    for dir in ["mypkg", "app"] {
        std::fs::create_dir_all(repo.0.join(dir)).map_err(|e| e.to_string())?;
    }
    repo.write("mypkg/over.py", OLD_PYTHON)?;
    repo.write("app/over.js", "exports.over = (qty) => qty > 10;\n")?;
    repo.write("package.json", "{}\n")?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "nested"])?;
    repo.write("mypkg/over.py", NEW_PYTHON)?;
    repo.write("app/over.js", "exports.over = (qty) => qty >= 10;\n")?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "ripr turns Python on by itself when the root has `pyproject.toml`, `setup.py`, `setup.cfg`, `requirements.txt`, `pytest.ini`, `tox.ini` or `noxfile.py`, Python source at the root or under `src/`, `tests/` or `test/`, or a Python package (`pyproject.toml`, `setup.py`, `setup.cfg` or `pytest.ini`, or `requirements.txt` beside `manage.py` or a `src/`, `tests/` or `test/` with Python source) up to three folders down, outside test, example and docs folders. It found none of these.",
        true,
    )?;
    // Beside a Cargo.toml, detection reads package source only at the root
    // and under `src/`, and the sentence says the same.
    require(
        &screen,
        "ripr turns TypeScript and JavaScript on by itself when the root has `tsconfig.json`, `jsconfig.json`, `deno.json` or `deno.jsonc`, TypeScript source under `src/` or `tests/`, or a `package.json` with JavaScript or TypeScript source beside it or under `src/`. It found none of these.",
        true,
    )?;
    repo.write("requirements.txt", "")?;
    repo.write("mypkg/over.py", OLD_PYTHON)?;
    let detected = repo.check_change()?;
    require(&detected, PYTHON_NOTE, false)?;
    require(&detected, DETECTION_REASON, false)
}

/// Without a `Cargo.toml` every directory the package rule reads is named.
#[test]
fn an_undetected_javascript_root_names_every_package_source_directory() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.git(&["rm", "-q", "-r", "Cargo.toml", "src", "over.py"])?;
    std::fs::create_dir_all(repo.0.join("app")).map_err(|e| e.to_string())?;
    repo.write("package.json", "{}\n")?;
    repo.write("app/over.js", "exports.over = (qty) => qty > 10;\n")?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "js"])?;
    repo.write("app/over.js", "exports.over = (qty) => qty >= 10;\n")?;
    let screen = repo.check_change()?;
    require(
        &screen,
        "source beside it or under `src/`, `lib/`, `test/`, `tests/`, `__tests__/` or `resources/`. It found none of these.",
        true,
    )
}

/// An explicit list decided, not detection: the edit below the note already
/// says so, and no detection sentence is printed.
#[test]
fn an_explicit_language_list_prints_no_detection_reason() -> Result<(), String> {
    let repo = Repo::create()?;
    repo.write("ripr.toml", "[languages]\nenabled = [\"rust\"]\n")?;
    repo.write("over.py", NEW_PYTHON)?;
    let screen = repo.check_change()?;
    require(&screen, PYTHON_NOTE, true)?;
    require(&screen, DETECTION_REASON, false)
}
