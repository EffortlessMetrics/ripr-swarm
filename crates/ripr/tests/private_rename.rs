//! RIPR-SPEC-0348 Rule 4 (#20251): renaming a private item at its
//! declaration and at every use reports nothing, and a real edit in the same
//! commit is still reported. Each case is a real Git commit pair read through
//! `check_workspace_with_config`.

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace_with_config};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?} did not start: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// Line and new text of every finding for the commit that turns `before` into
/// `after` in the file at `path`.
fn findings(path: &str, before: &str, after: &str) -> Result<Vec<String>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-private-rename-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    // `create_dir` refuses a path that already exists, so a directory or
    // link someone else placed under the shared temp dir is never written.
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    std::fs::create_dir(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"renamed\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", "")?;
    write(path, before)?;
    git(root, &["init", "-q"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "before"])?;
    write(path, after)?;
    git(root, &["commit", "-q", "-a", "-m", "after"])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript];
    let input = CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    };
    let output = check_workspace_with_config(input, &config)?;
    let mut lines = output
        .findings
        .iter()
        .map(|finding| finding.probe.location.line)
        .collect::<Vec<_>>();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines
        .into_iter()
        .map(|line| {
            let text = after
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or_default();
            format!("{line} {}", text.trim())
        })
        .collect())
}

const RUST: &str = "\
pub fn unit(text: &str) -> &str {
    skip_while(text, ' ')
}

pub fn limit(n: u32) -> u32 {
    n + 1
}

fn skip_while(text: &str, skipped: char) -> &str {
    let count = text.chars().skip_while(|c| *c != skipped).count();
    &text[count..]
}
";

const PYTHON: &str = "\
def _not_finite(value):
    if value != value:
        return \"NaN\"
    return \"\"


def ordinal(value):
    if _not_finite(value):
        return _not_finite(value)
    return f\"{value}th\"


def limit(n):
    return n + 1
";

const TYPESCRIPT: &str = "\
const RE = /^x/;
export function join(a: string, b: string): string {
  return a.replace(RE, \"\") + \"/\" + b;
}

export function limit(n: number): number {
  return n + 1;
}
";

/// Whether this build reads the language of `path`: the Rust-only build
/// leaves the preview languages out (#20634).
fn is_read(path: &str) -> bool {
    match path.rsplit('.').next() {
        Some("py") => cfg!(feature = "lang-python"),
        Some("ts") => cfg!(feature = "lang-typescript"),
        _ => true,
    }
}

#[test]
fn a_private_rename_reports_only_the_real_edit_beside_it() -> Result<(), String> {
    let cases = [
        (
            "src/lib.rs",
            RUST,
            RUST.replace("    skip_while(", "    trim_leading(")
                .replace("fn skip_while", "fn trim_leading"),
            "6 n + 2",
        ),
        (
            "src/app.py",
            PYTHON,
            PYTHON.replace("_not_finite", "_non_finite_text"),
            "14 return n + 2",
        ),
        (
            "src/app.ts",
            TYPESCRIPT,
            TYPESCRIPT.replace("RE", "LEADING"),
            "7 return n + 2;",
        ),
    ];
    for (path, before, after, edit) in cases.into_iter().filter(|case| is_read(case.0)) {
        assert_eq!(
            findings(path, before, &after)?,
            Vec::<String>::new(),
            "{path}"
        );
        let edited = after.replace("n + 1", "n + 2");
        assert_eq!(findings(path, before, &edited)?, vec![edit], "{path}");
    }
    Ok(())
}

/// The spelling matters in each of these, so the same rename is reported.
#[test]
fn a_rename_whose_spelling_is_visible_is_still_reported() -> Result<(), String> {
    let cases = [
        (
            "src/lib.rs",
            RUST.replace("fn skip_while", "#[unsafe(no_mangle)]\nfn skip_while"),
            ("skip_while(text", "trim_leading(text"),
        ),
        (
            "src/app.py",
            format!("{PYTHON}\n\nNAMES = {{\"text\": _not_finite}}\n"),
            ("_not_finite", "_non_finite_text"),
        ),
        (
            "src/app.ts",
            TYPESCRIPT.replace("a.replace(RE, \"\")", "String({ RE })"),
            ("RE", "LEADING"),
        ),
    ];
    for (path, before, (from, to)) in cases.into_iter().filter(|case| is_read(case.0)) {
        let after = before.replace(from, to);
        assert!(!findings(path, &before, &after)?.is_empty(), "{path}");
    }
    Ok(())
}
