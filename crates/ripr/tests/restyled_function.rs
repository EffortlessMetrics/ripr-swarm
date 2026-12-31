//! RIPR-SPEC-0348 Rule 10 (#23424): a function that clippy or rustfmt only
//! wrote in another style seeds no probe. Every case is one file of one real
//! Git commit.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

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
        .args(["-c", "user.name=Fixture"])
        .args(["-c", "user.email=fixture@example.invalid"])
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

/// The lines with a finding, for each case by its place in `cases`, of the
/// commit that turns every first text into the second.
fn lines_with_a_finding(
    name: &str,
    cases: &[(&str, &str)],
) -> Result<BTreeMap<usize, Vec<usize>>, String> {
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!("ripr-style-{name}-{}", std::process::id())),
    };
    let root = &repo.root;
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    std::fs::create_dir(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"style\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let modules: String = (0..cases.len())
        .map(|at| format!("pub mod case_{at};\n"))
        .collect();
    write("src/lib.rs", &modules)?;
    for (at, (before, _)) in cases.iter().enumerate() {
        write(&format!("src/case_{at}.rs"), before)?;
    }
    git(root, &["init", "-q"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "before"])?;
    for (at, (_, after)) in cases.iter().enumerate() {
        write(&format!("src/case_{at}.rs"), after)?;
    }
    git(root, &["commit", "-q", "-a", "-m", "after"])?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let mut found = BTreeMap::<usize, Vec<usize>>::new();
    for finding in &output.findings {
        let location = &finding.probe.location;
        let case = location
            .file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix("case_"))
            .and_then(|at| at.parse().ok())
            .ok_or_else(|| format!("unexpected file {}", location.file.display()))?;
        let lines = found.entry(case).or_default();
        if !lines.contains(&location.line) {
            lines.push(location.line);
        }
    }
    Ok(found)
}

#[test]
fn a_function_in_another_style_seeds_no_probe() -> Result<(), String> {
    let cases = [
        // semver, "Resolve manual_let_else pedantic clippy lint".
        (
            "pub fn matches(major: u64, minor: Option<u64>, patch: Option<u64>, seen: u64) -> bool {\n    let minor = match minor {\n        None => return true,\n        Some(minor) => minor,\n    };\n\n    let patch = match patch {\n        None => {\n            if major > 0 {\n                return seen >= minor;\n            } else {\n                return seen == minor;\n            }\n        }\n        Some(patch) => patch,\n    };\n    seen == minor + patch\n}\n",
            "pub fn matches(major: u64, minor: Option<u64>, patch: Option<u64>, seen: u64) -> bool {\n    let Some(minor) = minor else {\n        return true;\n    };\n\n    let Some(patch) = patch else {\n        if major > 0 {\n            return seen >= minor;\n        } else {\n            return seen == minor;\n        }\n    };\n    seen == minor + patch\n}\n",
        ),
        // humantime, "Fix formatting with cargo fmt".
        (
            "pub fn check(zero: bool) -> Result<(), u8> {\n    if zero {\n        return Ok(())\n    }\n    Err(1)\n}\n",
            "pub fn check(zero: bool) -> Result<(), u8> {\n    if zero {\n        return Ok(());\n    }\n    Err(1)\n}\n",
        ),
        // `question_mark`.
        (
            "pub fn twice(n: Option<u8>) -> Option<u8> {\n    let n = match n {\n        Some(n) => n,\n        None => return None,\n    };\n    Some(n * 2)\n}\n",
            "pub fn twice(n: Option<u8>) -> Option<u8> {\n    let n = n?;\n    Some(n * 2)\n}\n",
        ),
        // `needless_return`.
        (
            "pub fn cap(n: i32) -> i32 {\n    if n > 5 {\n        return 5;\n    } else {\n        return n;\n    }\n}\n",
            "pub fn cap(n: i32) -> i32 {\n    if n > 5 { 5 } else { n }\n}\n",
        ),
        // `uninlined_format_args`, `redundant_field_names`.
        (
            "pub struct Named {\n    pub text: String,\n}\npub fn named(n: i32) -> Named {\n    let text = format!(\"{} a\", n);\n    Named { text: text }\n}\n",
            "pub struct Named {\n    pub text: String,\n}\npub fn named(n: i32) -> Named {\n    let text = format!(\"{n} a\");\n    Named { text }\n}\n",
        ),
        // `collapsible_if`, `redundant_closure`.
        (
            "pub fn sum(all: bool, n: &[i32]) -> i32 {\n    if all {\n        if n.len() > 2 {\n            return n.iter().map(|x| twice(x)).sum();\n        }\n    }\n    0\n}\nfn twice(n: &i32) -> i32 {\n    n * 2\n}\n",
            "pub fn sum(all: bool, n: &[i32]) -> i32 {\n    if all && n.len() > 2 {\n        return n.iter().map(twice).sum();\n    }\n    0\n}\nfn twice(n: &i32) -> i32 {\n    n * 2\n}\n",
        ),
        // Methods in another order (#23416): git cuts both in the middle, at the
        // closing line they share.
        (
            "pub struct Cart {\n    total: u32,\n}\n\nimpl Cart {\n    pub fn new(total: u32) -> Self {\n        Self { total }\n    }\n\n    fn off(&self) -> u32 {\n        self.total / 10\n    }\n\n    fn fee(&self) -> Result<u32, String> {\n        if self.total > 100 {\n            return Ok(0);\n        }\n        if self.total == 0 {\n            return Err(\"empty\".to_string());\n        }\n        Ok(5)\n    }\n\n    pub fn price(&self) -> Result<u32, String> {\n        let mut price = self.total;\n        if price > 50 {\n            price -= self.off();\n        }\n        price += self.fee()?;\n        Ok(price)\n    }\n}\n",
            "pub struct Cart {\n    total: u32,\n}\n\nimpl Cart {\n    pub fn new(total: u32) -> Self {\n        Self { total }\n    }\n\n    pub fn price(&self) -> Result<u32, String> {\n        let mut price = self.total;\n        if price > 50 {\n            price -= self.off();\n        }\n        price += self.fee()?;\n        Ok(price)\n    }\n\n    fn fee(&self) -> Result<u32, String> {\n        if self.total > 100 {\n            return Ok(0);\n        }\n        if self.total == 0 {\n            return Err(\"empty\".to_string());\n        }\n        Ok(5)\n    }\n\n    fn off(&self) -> u32 {\n        self.total / 10\n    }\n}\n",
        ),
    ];
    assert_eq!(lines_with_a_finding("same", &cases)?, BTreeMap::new());
    Ok(())
}

#[test]
fn a_change_of_meaning_beside_a_rewrite_keeps_its_finding() -> Result<(), String> {
    let cases = [
        // The rewrite returns another value.
        (
            "pub fn twice(n: Option<u8>) -> u8 {\n    let n = match n {\n        Some(n) => n,\n        None => return 0,\n    };\n    n * 2\n}\n",
            "pub fn twice(n: Option<u8>) -> u8 {\n    let Some(n) = n else {\n        return 1;\n    };\n    n * 2\n}\n",
        ),
        // The last line changed too, and it alone.
        (
            "pub fn twice(n: Option<u8>) -> u8 {\n    let n = match n {\n        Some(n) => n,\n        None => return 0,\n    };\n    n * 2\n}\n",
            "pub fn twice(n: Option<u8>) -> u8 {\n    let Some(n) = n else {\n        return 0;\n    };\n    n * 3\n}\n",
        ),
        // The arguments change places.
        (
            "pub fn pair(a: i32, b: i32) -> String {\n    format!(\"{} {}\", a, b)\n}\n",
            "pub fn pair(a: i32, b: i32) -> String {\n    format!(\"{b} {a}\")\n}\n",
        ),
        // `+` and `+=` may be two functions.
        (
            "pub fn add(mut n: i32) -> i32 {\n    n = n + 2;\n    n\n}\n",
            "pub fn add(mut n: i32) -> i32 {\n    n += 2;\n    n\n}\n",
        ),
    ];
    let found = lines_with_a_finding("other", &cases)?;
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert_eq!(found.get(&1), Some(&vec![5]), "only `n * 3` changed");
    Ok(())
}
