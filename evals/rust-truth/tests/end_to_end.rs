//! Runs the instrument on a small real crate and checks each answer against
//! what its tests are known to do. The mutant list is empty here, so these
//! cases need git and cargo only.
#![cfg(unix)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BASE: &str = r#"#![deny(warnings)] pub fn price(amount: u32) -> u32 {
    if amount > 100 { amount - 10 } else { amount }
}

pub fn fee() -> u32 {
    3
}

// Old words.
pub fn unused(x: u32) -> u32 {
    x + 1
}

pub fn also_unused() {}

#[cfg(windows)]
pub fn elsewhere() -> u32 {
    1
}

pub fn broken_today() -> u32 {
    1
}

pub fn both() -> u32 {
    let a = 3;
    // The next line alone, put back, leaves `extra` unused.
    a
}
"#;

const TESTS: &str = "use shop::*;\n\
    #[test]\nfn far() { assert_eq!((price(50), price(200)), (50, 190)); }\n\
    #[test]\nfn fee_is_exact() { assert_eq!(fee(), 4); }\n\
    #[test]\nfn both_is_exact() { assert_eq!(both(), 4); }\n\
    #[test]\nfn red_at_head() { assert_eq!(broken_today(), 1); }\n";

type Outcome<T> = Result<T, String>;

struct Shop(PathBuf);

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) -> Outcome<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn ok(command: &mut Command) -> Outcome<Output> {
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(output);
    }
    Err(format!(
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

impl Shop {
    fn new(name: &str) -> Outcome<Self> {
        let dir =
            std::env::temp_dir().join(format!("rust-truth-e2e-{name}-{}", std::process::id()));
        let shop = Self(dir);
        let repo = shop.0.join("repo");
        write(
            &repo.join("Cargo.toml"),
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\ndoctest = false\n",
        )?;
        write(&repo.join("src/lib.rs"), BASE)?;
        write(&repo.join("tests/shop.rs"), TESTS)?;
        shop.git(&["init", "-q"])?;
        shop.commit()?;
        let head = BASE
            .replace("amount > 100", "amount >= 100")
            .replace("    3\n", "    4\n")
            .replace("let a = 3;", "let a = 3; let extra = 1;")
            .replace("    a\n}", "    a + extra\n}")
            .replace("Old words", "New words")
            .replace("x + 1", "x + 2")
            .replace("elsewhere() -> u32 {\n    1", "elsewhere() -> u32 {\n    2")
            .replace(
                "broken_today() -> u32 {\n    1",
                "broken_today() -> u32 {\n    2",
            );
        write(&repo.join("src/lib.rs"), &head)?;
        shop.commit()?;
        let list = shop.0.join("no-mutants");
        write(&list, "#!/bin/sh\necho '[]'\n")?;
        ok(Command::new("chmod").arg("+x").arg(&list))?;
        Ok(shop)
    }

    fn git(&self, args: &[&str]) -> Outcome<Output> {
        ok(Command::new("git")
            .arg("-C")
            .arg(self.0.join("repo"))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args))
    }

    fn commit(&self) -> Outcome<()> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "-m", "x"]).map(|_| ())
    }

    fn measure(&self, out: &str, extra: &[&str]) -> Outcome<(Value, String)> {
        let out = self.0.join(out);
        let done = ok(Command::new(env!("CARGO_BIN_EXE_rust-truth"))
            .args(["run", "--base", "HEAD~1", "--head", "HEAD", "--repo"])
            .arg(self.0.join("repo"))
            .arg("--out")
            .arg(&out)
            .arg("--cargo-mutants")
            .arg(self.0.join("no-mutants"))
            .args(extra)
            .env_remove("CARGO_TARGET_DIR"))?;
        let text = std::fs::read_to_string(out.join("receipt.json")).map_err(|e| e.to_string())?;
        let receipt = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok((receipt, String::from_utf8_lossy(&done.stdout).into_owned()))
    }

    fn repair(&self) -> Outcome<Output> {
        Command::new(env!("CARGO_BIN_EXE_rust-truth"))
            .arg("repair")
            .arg("--before")
            .arg(self.0.join("first/receipt.json"))
            .arg("--after")
            .arg(self.0.join("second/receipt.json"))
            .output()
            .map_err(|e| e.to_string())
    }
}

fn row(receipt: &Value, line: u64) -> Outcome<&Value> {
    let rows = receipt["variants"].as_array().ok_or("no variants")?;
    let row = rows.iter().find(|v| v["first_line"] == line);
    row.ok_or_else(|| format!("no variant on line {line}: {rows:?}"))
}

#[test]
fn each_changed_line_gets_the_answer_its_tests_give() -> Outcome<()> {
    let shop = Shop::new("answers")?;
    let (receipt, cards) = shop.measure("first", &[])?;
    // The boundary: 50 and 200 pass on both versions.
    assert_eq!(row(&receipt, 2)?["verdict"], "missed", "{receipt:#}");
    assert_eq!(row(&receipt, 2)?["tests_run"], 3);
    // The constant: one exact test fails.
    let fee = row(&receipt, 6)?;
    assert_eq!(fee["verdict"], "caught");
    let by = fee["noticed_by"][0].as_str().unwrap_or_default();
    assert!(by.ends_with(" fee_is_exact"), "{by}");
    // A comment holds no code; the next two are in no test program.
    assert_eq!(row(&receipt, 9)?["verdict"], "same_code");
    assert_eq!(row(&receipt, 11)?["verdict"], "no_program_difference");
    assert_eq!(row(&receipt, 18)?["verdict"], "no_program_difference");
    // Warnings are errors in this crate, yet a lint decides nothing.
    assert_eq!(row(&receipt, 28)?["verdict"], "caught");
    // `red_at_head` fails on the head version. It is named, and the old code
    // that would make it pass is not reported as noticed.
    assert_eq!(row(&receipt, 22)?["verdict"], "missed");
    assert_eq!(receipt["tests"]["stable"], 3);
    let unstable = receipt["tests"]["unstable_or_failing_at_head"].to_string();
    assert!(unstable.contains("red_at_head"), "{unstable}");
    assert_eq!(receipt["restored"], true);
    assert!(
        cards.contains("these lines change no test result: src/lib.rs:2-2, "),
        "{cards}"
    );
    assert!(!cards.contains("src/lib.rs:6"), "{cards}");
    // The caller's checkout is untouched.
    assert!(shop.git(&["status", "--porcelain"])?.stdout.is_empty());
    Ok(())
}

#[test]
fn a_repair_counts_only_when_it_notices_the_wrong_version() -> Outcome<()> {
    let shop = Shop::new("repair")?;
    shop.measure("first", &["--only", ":2-2"])?;
    let overlay = shop.0.join("overlay/tests/boundary.rs");
    let at = overlay.display().to_string();
    let dir = at.trim_end_matches("/tests/boundary.rs").to_string();

    write(
        &overlay,
        "#[test]\nfn near() { assert_eq!(shop::price(101), 91); }\n",
    )?;
    shop.measure("second", &["--only", ":2-2", "--overlay", &dir])?;
    assert!(
        !shop.repair()?.status.success(),
        "a blind test was accepted"
    );

    std::fs::remove_dir_all(shop.0.join("second")).map_err(|e| e.to_string())?;
    write(
        &overlay,
        "#[test]\nfn on() { assert_eq!(shop::price(100), 90); }\n",
    )?;
    shop.measure("second", &["--only", ":2-2", "--overlay", &dir])?;
    let accepted = shop.repair()?;
    assert!(accepted.status.success());
    let text = String::from_utf8_lossy(&accepted.stdout).into_owned();
    assert!(text.contains("boundary:test on"), "{text}");
    Ok(())
}

/// Neither hunk builds without the other, so only undoing both can show that
/// no test notices, and only a test of the new name makes undoing impossible.
#[test]
fn hunks_that_need_each_other_are_undone_together() -> Outcome<()> {
    let shop = Shop::new("whole")?;
    let repo = shop.0.join("repo");
    write(
        &repo.join("tests/shop.rs"),
        "#[test]\nfn low() { assert_eq!(shop::f(5), 5); }\n",
    )?;
    write(
        &repo.join("src/lib.rs"),
        "pub fn f(x: u32) -> u32 {\n    x\n}\n\npub fn g() {}\n",
    )?;
    shop.commit()?;
    let head = "pub fn f(x: u32) -> u32 {\n    limit(x)\n}\n\npub fn g() {}\n\n\
        pub fn limit(x: u32) -> u32 {\n    x.min(10)\n}\n";
    write(&repo.join("src/lib.rs"), head)?;
    shop.commit()?;
    let (receipt, said) = shop.measure("first", &[])?;
    assert_eq!(row(&receipt, 0)?["verdict"], "missed", "{receipt:#}");
    assert!(said.contains("The whole change can be undone"), "{said}");

    write(
        &repo.join("tests/limit.rs"),
        "#[test]\nfn t() { assert_eq!(shop::limit(11), 10); }\n",
    )?;
    shop.git(&["add", "-A"])?;
    shop.git(&["commit", "-q", "--amend", "-m", "x"])?;
    let (receipt, said) = shop.measure("second", &[])?;
    assert_eq!(
        row(&receipt, 0)?["verdict"],
        "tests_do_not_build",
        "{receipt:#}"
    );
    assert!(!said.contains("undone"), "{said}");

    // An empty test that only names the new function makes the old code fail
    // to build. That closes nothing.
    std::fs::remove_file(repo.join("tests/limit.rs")).map_err(|e| e.to_string())?;
    std::fs::remove_dir_all(shop.0.join("second")).map_err(|e| e.to_string())?;
    shop.git(&["add", "-A"])?;
    shop.git(&["commit", "-q", "--amend", "-m", "x"])?;
    std::fs::remove_dir_all(shop.0.join("first")).map_err(|e| e.to_string())?;
    shop.measure("first", &[])?;
    let overlay = shop.0.join("overlay");
    write(
        &overlay.join("tests/empty.rs"),
        "#[test]\nfn t() { let _ = shop::limit; }\n",
    )?;
    let dir = overlay.display().to_string();
    shop.measure("second", &["--overlay", &dir])?;
    assert!(
        !shop.repair()?.status.success(),
        "an empty test was accepted"
    );
    Ok(())
}

/// A mutant in compiled-out code is no gap; one in a function that nothing
/// calls is.
#[test]
fn compiled_out_code_is_told_from_code_no_test_holds() -> Outcome<()> {
    let shop = Shop::new("cfg")?;
    let repo = shop.0.join("repo");
    let base = "#[cfg(windows)]\npub fn a(x: u32) -> u32 {\n    x + 1\n}\n\
        pub fn b(x: u32) -> u32 {\n    x + 1\n}\npub fn c() {}\n";
    write(
        &repo.join("tests/shop.rs"),
        "#[test]\nfn runs() { shop::c(); }\n",
    )?;
    write(&repo.join("src/lib.rs"), base)?;
    shop.commit()?;
    write(&repo.join("src/lib.rs"), &base.replace("x + 1", "x + 2"))?;
    shop.commit()?;
    let mutant = |line: u64| {
        serde_json::json!({
            "file": "src/lib.rs", "name": format!("src/lib.rs:{line}:7: replace + with -"),
            "genre": "BinaryOperator", "replacement": "-",
            "span": {"start": {"line": line, "column": 7}, "end": {"line": line, "column": 8}},
            "diff": "--- a\n+++ b\n@@ -1 +1 @@\n-    x + 2\n+    x - 2\n",
        })
    };
    let list = serde_json::json!([mutant(3), mutant(6)]);
    write(
        &shop.0.join("no-mutants"),
        &format!("#!/bin/sh\ncat <<'END'\n{list}\nEND\n"),
    )?;
    let (receipt, _) = shop.measure("first", &["--only", "replace + with -"])?;
    assert_eq!(
        row(&receipt, 3)?["verdict"],
        "not_in_this_build",
        "{receipt:#}"
    );
    assert_eq!(row(&receipt, 6)?["verdict"], "in_no_test_program");
    Ok(())
}

/// `near` is run by a unit test, `far` by nothing, `told` by a documentation
/// test only.
#[test]
#[ignore = "needs the llvm-tools component"]
fn coverage_names_unrun_lines_and_leaves_doctested_ones_open() -> Outcome<()> {
    let shop = Shop::new("coverage")?;
    let repo = shop.0.join("repo");
    let base = "pub fn near() -> u32 {\n    1\n}\npub fn far<T>(_: T) -> u32 {\n    1\n}\n\
        /// ```\n/// assert_eq!(shop::told(), 2);\n/// ```\npub fn told() -> u32 {\n    1\n}\npub mod one;\n";
    // Its only code shares the line of its signature, in a file of its own.
    let one = "/// ```\n/// shop::one::line();\n/// ```\npub fn line() -> u32 { 1 }\n";
    write(&repo.join("src/one.rs"), one)?;
    write(
        &repo.join("tests/shop.rs"),
        "#[test]\nfn runs() { shop::near(); }\n",
    )?;
    let manifest = std::fs::read_to_string(repo.join("Cargo.toml")).map_err(|e| e.to_string())?;
    write(
        &repo.join("Cargo.toml"),
        &manifest.replace("doctest = false\n", ""),
    )?;
    write(&repo.join("src/lib.rs"), base)?;
    shop.commit()?;
    write(
        &repo.join("src/lib.rs"),
        &base.replace("    1\n", "    2\n"),
    )?;
    write(&repo.join("src/one.rs"), &one.replace("{ 1 }", "{ 2 }"))?;
    shop.commit()?;
    let (receipt, _) = shop.measure("first", &["--coverage"])?;
    let states: Vec<(u64, &str)> = receipt["lines_not_run"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| Some((l["line"].as_u64()?, l["state"].as_str()?)))
        .collect();
    assert_eq!(
        states,
        vec![
            (5, "maybe_doctest"),
            (11, "maybe_doctest"),
            (4, "maybe_doctest")
        ],
        "{receipt:#}"
    );
    let near = row(&receipt, 2)?;
    let by = near["reached_by"][0].as_str().unwrap_or_default();
    assert!(by.ends_with(" runs"), "{near}");
    // Only the documentation test holds `told`, and it checks its value.
    let told = row(&receipt, 11)?;
    assert_eq!(told["verdict"], "caught", "{told}");
    assert_eq!(row(&receipt, 5)?["verdict"], "no_program_difference");
    Ok(())
}

#[test]
fn a_project_whose_tests_never_run_is_refused() -> Outcome<()> {
    let shop = Shop::new("empty")?;
    write(
        &shop.0.join("repo/tests/shop.rs"),
        "#[test]\n#[ignore]\nfn later() {}\n",
    )?;
    shop.git(&["commit", "-q", "-a", "--amend", "-m", "x"])?;
    match shop.measure("first", &[]) {
        Err(why) => assert!(why.contains("no test passes on the head version"), "{why}"),
        Ok((receipt, _)) => return Err(format!("accepted: {receipt}")),
    }
    Ok(())
}
