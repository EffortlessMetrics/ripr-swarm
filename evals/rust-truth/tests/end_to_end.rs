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
        self.measure_with(out, extra, &[])
    }

    fn measure_with(
        &self,
        out: &str,
        extra: &[&str],
        env: &[(&str, &str)],
    ) -> Outcome<(Value, String)> {
        let out = self.0.join(out);
        let done = ok(Command::new(env!("CARGO_BIN_EXE_rust-truth"))
            .args(["run", "--base", "HEAD~1", "--head", "HEAD", "--repo"])
            .arg(self.0.join("repo"))
            .arg("--out")
            .arg(&out)
            .arg("--cargo-mutants")
            .arg(self.0.join("no-mutants"))
            .args(extra)
            .envs(env.iter().copied())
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

/// A project given as files, once before the change and once after it, and the
/// mutants to report for it.
struct Case<'a> {
    name: &'a str,
    manifest: &'a str,
    same: &'a [(&'a str, &'a str)],
    file: &'a str,
    old: &'a str,
    new: &'a str,
    /// Line, old text, new text: one operator each.
    mutants: &'a [(usize, &'a str, &'a str)],
}

impl Case<'_> {
    fn shop(&self) -> Outcome<Shop> {
        let shop = Shop::new(self.name)?;
        let repo = shop.0.join("repo");
        std::fs::remove_dir_all(repo.join("tests")).map_err(|e| e.to_string())?;
        std::fs::remove_file(repo.join("src/lib.rs")).map_err(|e| e.to_string())?;
        write(
            &repo.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{}",
                self.manifest
            ),
        )?;
        for (file, text) in self.same {
            write(&repo.join(file), text)?;
        }
        write(&repo.join(self.file), self.old)?;
        shop.commit()?;
        write(&repo.join(self.file), self.new)?;
        shop.commit()?;
        let mut list = Vec::new();
        for (line, from, to) in self.mutants {
            let text = self.new.lines().nth(line - 1).ok_or("no such line")?;
            let column = text.find(from).ok_or("no such text")? + 1;
            list.push(serde_json::json!({
                "file": self.file, "name": format!("line {line}: replace {from} with {to}"),
                "genre": "BinaryOperator", "replacement": to,
                "span": {"start": {"line": line, "column": column},
                    "end": {"line": line, "column": column + from.len()}},
                "diff": format!("--- a\n+++ b\n@@ -1 +1 @@\n-{text}\n+{}\n", text.replacen(from, to, 1)),
            }));
        }
        let list = serde_json::json!(list);
        write(
            &shop.0.join("no-mutants"),
            &format!("#!/bin/sh\ncat <<'END'\n{list}\nEND\n"),
        )?;
        Ok(shop)
    }
}

fn verdict<'a>(receipt: &'a Value, name: &str) -> Outcome<&'a str> {
    let rows = receipt["variants"].as_array().ok_or("no variants")?;
    let row = rows
        .iter()
        .find(|v| v["name"].as_str().is_some_and(|n| n.contains(name)));
    let row = row.ok_or_else(|| format!("no variant {name}: {receipt:#}"))?;
    row["verdict"]
        .as_str()
        .ok_or_else(|| "no verdict".to_string())
}

const NO_DOCTESTS: &str = "[lib]\ndoctest = false\n";

/// The first failure leaves a directory behind that fails the test for good.
/// It stands outside the tree, where no clean-up reaches.
#[test]
fn a_test_broken_by_an_earlier_version_notices_nothing_later() -> Outcome<()> {
    let marker = std::env::temp_dir().join(format!("rust-truth-leak-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&marker);
    let test = format!(
        "#[test]\nfn writes() {{\n    std::fs::create_dir({marker:?}).unwrap();\n    \
         assert_eq!(shop::one(), 1);\n    std::fs::remove_dir({marker:?}).unwrap();\n}}\n"
    );
    let case = Case {
        name: "leak",
        manifest: NO_DOCTESTS,
        same: &[("tests/t.rs", &test)],
        file: "src/lib.rs",
        old: "pub fn one() -> u32 {\n    1\n}\npub fn big(x: u32) -> bool {\n    x >= 9\n}\n",
        new: "pub fn one() -> u32 {\n    0 + 1\n}\npub fn big(x: u32) -> bool {\n    x > 9\n}\n",
        mutants: &[(2, "+", "*"), (5, ">", "<")],
    };
    let measured = case.shop()?.measure("first", &[]);
    let _ = std::fs::remove_dir_all(&marker);
    let (receipt, _) = measured?;
    assert_ne!(verdict(&receipt, "line 5")?, "caught", "{receipt:#}");
    assert_eq!(verdict(&receipt, "line 2")?, "inconclusive");
    Ok(())
}

/// The test program holds none of the changed code: it starts an example, and
/// another one reads the source.
#[test]
fn an_unchanged_test_program_can_notice_too() -> Outcome<()> {
    let run = "#[test]\nfn prints() {\n    let exe = std::env::current_exe().unwrap();\n    \
        let dir = exe.ancestors().find(|d| d.join(\"examples\").is_dir()).unwrap();\n    \
        let out = std::process::Command::new(dir.join(\"examples/ex\")).output().unwrap();\n    \
        assert_eq!(out.stdout, b\"4\\n\");\n}\n";
    let case = Case {
        name: "example",
        manifest: NO_DOCTESTS,
        same: &[
            ("tests/t.rs", run),
            (
                "examples/ex.rs",
                "fn main() { println!(\"{}\", shop::twice(2)); }\n",
            ),
        ],
        file: "src/lib.rs",
        old: "pub fn twice(x: u32) -> u32 {\n    x\n}\n",
        new: "pub fn twice(x: u32) -> u32 {\n    x * 2\n}\n",
        mutants: &[(2, "*", "-")],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(verdict(&receipt, "put the old")?, "caught", "{receipt:#}");
    assert_eq!(verdict(&receipt, "line 2")?, "caught");

    let reads = "#[test]\nfn t() {\n    let text = std::fs::read_to_string(\"src/lib.rs\").unwrap();\n    \
                 assert!(text.contains(\"x * 2\"));\n}\n";
    let case = Case {
        name: "source",
        same: &[("tests/t.rs", reads)],
        mutants: &[],
        ..case
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(verdict(&receipt, "put the old")?, "caught", "{receipt:#}");
    Ok(())
}

/// The old text is longer, so the lines below it move and the program changes,
/// though the feature is off and none of the old code is in it.
#[test]
fn moved_line_numbers_are_not_the_old_code() -> Outcome<()> {
    let below = "pub fn on(x: Option<u32>) -> u32 {\n    x.expect(\"some\")\n}\n";
    let gate = "#[cfg(feature = \"extra\")]\npub fn extra() -> u32 {\n";
    let case = Case {
        name: "shift",
        manifest: "[features]\nextra = []\n[lib]\ndoctest = false\n",
        same: &[(
            "tests/t.rs",
            "#[test]\nfn t() { assert_eq!(shop::on(Some(1)), 1); }\n",
        )],
        file: "src/lib.rs",
        old: &format!("{gate}    let a = 1;\n    let b = 2;\n    a + b\n}}\n{below}"),
        new: &format!("{gate}    4\n}}\n{below}"),
        mutants: &[],
    };
    let shop = case.shop()?;
    let (receipt, said) = shop.measure("first", &[])?;
    assert_eq!(
        verdict(&receipt, "put the old")?,
        "no_program_difference",
        "{receipt:#}"
    );
    assert!(!said.contains("undone"), "{said}");
    // With the feature on the code is built, but no test program keeps it.
    let (receipt, _) = shop.measure("second", &["--cargo-arg", "--features=extra"])?;
    assert_eq!(verdict(&receipt, "put the old")?, "no_program_difference");
    Ok(())
}

/// A unit test that starts the project's own program must not see the program
/// that the version before left.
#[test]
fn a_unit_test_does_not_see_the_program_of_the_last_version() -> Outcome<()> {
    let tests = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn cli() {\n        \
        let exe = std::env::current_exe().unwrap();\n        \
        let bin = exe.ancestors().map(|d| d.join(\"shop\")).find(|p| p.is_file()).unwrap();\n        \
        let out = std::process::Command::new(bin).output().unwrap();\n        \
        assert_eq!(out.stdout, b\"3\\n\");\n        super::idle(1);\n    }\n}\n";
    let case = Case {
        name: "stale",
        manifest: NO_DOCTESTS,
        same: &[
            (
                "src/main.rs",
                "fn main() { println!(\"{}\", shop::value()); }\n",
            ),
            ("tests/t.rs", "#[test]\nfn t() {}\n"),
        ],
        file: "src/lib.rs",
        old: &format!(
            "pub fn value() -> u32 {{\n    3\n}}\npub fn idle(x: u32) -> u32 {{\n    x\n}}\n{tests}"
        ),
        new: &format!(
            "pub fn value() -> u32 {{\n    1 + 2\n}}\npub fn idle(x: u32) -> u32 {{\n    x + 1\n}}\n{tests}"
        ),
        mutants: &[(2, "+", "*"), (5, "+", "*")],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(verdict(&receipt, "line 2")?, "caught", "{receipt:#}");
    assert_eq!(verdict(&receipt, "line 5")?, "missed", "{receipt:#}");
    Ok(())
}

/// Tests of a macro crate need the compiler's own libraries to start.
#[test]
fn unit_tests_of_a_macro_crate_run() -> Outcome<()> {
    let tests = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { assert!(!super::over(2)); }\n}\n\
        #[proc_macro]\npub fn nothing(input: proc_macro::TokenStream) -> proc_macro::TokenStream { input }\n";
    let case = Case {
        name: "macro",
        manifest: "[lib]\nproc-macro = true\ndoctest = false\n",
        same: &[],
        file: "src/lib.rs",
        old: &format!("fn over(x: u32) -> bool {{\n    x > 3\n}}\n{tests}"),
        new: &format!("fn over(x: u32) -> bool {{\n    x > 2\n}}\n{tests}"),
        mutants: &[(2, ">", ">=")],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(receipt["tests"]["stable"], 1, "{receipt:#}");
    assert_eq!(verdict(&receipt, "line 2")?, "caught");
    Ok(())
}

/// Each test counts its own runs, so it can fail at a chosen one.
#[test]
fn a_test_that_flickers_notices_nothing() -> Outcome<()> {
    let count = std::env::temp_dir().join(format!("rust-truth-count-{}", std::process::id()));
    let _ = std::fs::remove_file(&count);
    // Runs 1 and 2 are the head version. Runs 3 and 4 are the wrong version,
    // and both fail; run 5 does not.
    let test = format!(
        "#[test]\nfn t() {{\n    let runs = std::fs::read_to_string({count:?}).unwrap_or_default();\n    \
         std::fs::write({count:?}, format!(\"{{runs}}x\")).unwrap();\n    \
         assert!(!(2..4).contains(&runs.len()));\n    assert!(shop::f() > 0);\n}}\n"
    );
    let case = Case {
        name: "flicker",
        manifest: NO_DOCTESTS,
        same: &[("tests/t.rs", &test)],
        file: "src/lib.rs",
        old: "pub fn f() -> u32 {\n    1\n}\n",
        new: "pub fn f() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let measured = case.shop()?.measure("first", &[]);
    let _ = std::fs::remove_file(&count);
    let (receipt, _) = measured?;
    assert_eq!(verdict(&receipt, "put the old")?, "flaky", "{receipt:#}");
    Ok(())
}

/// The same for a documentation test. The unit test asserts nothing, so the
/// answer rests on the documentation test alone.
#[test]
fn a_documentation_test_that_flickers_notices_nothing() -> Outcome<()> {
    let count = std::env::temp_dir().join(format!("rust-truth-doc-{}", std::process::id()));
    let _ = std::fs::remove_file(&count);
    let doc = format!(
        "/// ```\n/// let runs = std::fs::read_to_string({count:?}).unwrap_or_default();\n\
         /// std::fs::write({count:?}, format!(\"{{runs}}x\")).unwrap();\n\
         /// assert!(!(2..4).contains(&runs.len()));\n/// ```\npub fn f() -> u32 {{\n"
    );
    let case = Case {
        name: "doc",
        manifest: "",
        same: &[("tests/t.rs", "#[test]\nfn t() { shop::f(); }\n")],
        file: "src/lib.rs",
        old: &format!("{doc}    1\n}}\n"),
        new: &format!("{doc}    2\n}}\n"),
        mutants: &[],
    };
    let measured = case.shop()?.measure("first", &[]);
    let _ = std::fs::remove_file(&count);
    let (receipt, _) = measured?;
    assert_eq!(verdict(&receipt, "put the old")?, "flaky", "{receipt:#}");
    Ok(())
}

/// A version that aborts takes the whole test program down; one that hangs
/// settles nothing.
#[test]
fn an_abort_is_noticed_and_a_hang_is_not() -> Outcome<()> {
    let case = Case {
        name: "abort",
        manifest: NO_DOCTESTS,
        same: &[(
            "tests/t.rs",
            "#[test]\nfn a() {}\n#[test]\nfn b() { shop::f(1); }\n",
        )],
        file: "src/lib.rs",
        old: "pub fn f(x: u32) {\n    if x > 3 { std::process::abort(); }\n}\n",
        new: "pub fn f(x: u32) {\n    if x > 2 { std::process::abort(); }\n}\n",
        mutants: &[(2, ">", "<")],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(verdict(&receipt, "line 2")?, "caught", "{receipt:#}");
    assert_eq!(verdict(&receipt, "put the old")?, "missed");
    let case = Case {
        name: "hang",
        old: "pub fn f(x: u32) {\n    while x > 3 {}\n}\n",
        new: "pub fn f(x: u32) {\n    while x > 2 {}\n}\n",
        mutants: &[(2, ">", "<")],
        ..case
    };
    let shop = case.shop()?;
    let (receipt, _) = shop.measure("first", &["--only", "line 2", "--limit-secs", "2"])?;
    assert_eq!(verdict(&receipt, "line 2")?, "timeout", "{receipt:#}");
    Ok(())
}

/// A test program of its own kind prints nothing and only its exit status
/// speaks, unless a limit ended it.
#[test]
fn a_silent_test_program_counts_as_one_test() -> Outcome<()> {
    let case = Case {
        name: "silent",
        manifest: "[lib]\ndoctest = false\n[[test]]\nname = \"t\"\nharness = false\n",
        same: &[("tests/t.rs", "fn main() { assert_eq!(shop::f(1), 0); }\n")],
        file: "src/lib.rs",
        old: "pub fn f(mut x: u32) -> u32 {\n    while x > 5 {}\n    x -= x;\n    x\n}\n",
        new: "pub fn f(mut x: u32) -> u32 {\n    while x > 4 {}\n    x -= 1;\n    x\n}\n",
        mutants: &[(2, ">", "<"), (3, "-=", "+=")],
    };
    let (receipt, _) = case.shop()?.measure("first", &["--limit-secs", "2"])?;
    assert_eq!(verdict(&receipt, "line 3")?, "caught", "{receipt:#}");
    assert_eq!(verdict(&receipt, "line 2")?, "timeout", "{receipt:#}");
    Ok(())
}

/// The memory limit is this tool's, so running into it is no answer.
#[test]
fn a_version_that_runs_out_of_memory_settles_nothing() -> Outcome<()> {
    let case = Case {
        name: "memory",
        manifest: NO_DOCTESTS,
        same: &[(
            "tests/t.rs",
            "#[test]\nfn t() { assert_eq!(shop::f(3), 3); }\n",
        )],
        file: "src/lib.rs",
        old: "pub fn f(gb: usize) -> usize {\n    let v = vec![1u8; gb];\n    v.len()\n}\n",
        new: "pub fn f(gb: usize) -> usize {\n    let v = vec![1u8; gb + 0];\n    v.len()\n}\n",
        mutants: &[(2, "+ 0", "<< 33")],
    };
    let (receipt, _) = case.shop()?.measure("first", &["--memory-gb", "2"])?;
    assert_eq!(verdict(&receipt, "line 2")?, "inconclusive", "{receipt:#}");
    Ok(())
}

/// Flags set for a target would push out flags set for every build.
#[test]
fn the_lint_cap_holds_beside_flags_of_the_project() -> Outcome<()> {
    for (name, table) in [("build", "[build]"), ("target", "[target.'cfg(unix)']")] {
        let config = format!("{table}\nrustflags = [\"--cfg\", \"own\", \"-Dwarnings\"]\n");
        let case = Case {
            name,
            manifest: NO_DOCTESTS,
            same: &[
                (".cargo/config.toml", &config),
                (
                    "tests/t.rs",
                    "#[test]\nfn t() { assert_eq!(shop::f(), 3); assert!(cfg!(own)); }\n",
                ),
            ],
            file: "src/lib.rs",
            old: "pub fn f() -> u32 {\n    let a = 2;\n    let _b = 1;\n    a\n}\n",
            new: "pub fn f() -> u32 {\n    let a = 2; let b = 1;\n    let _b = 1;\n    a + b\n}\n",
            mutants: &[],
        };
        let (receipt, _) = case.shop()?.measure("first", &["--only", ":4-4"])?;
        assert_eq!(verdict(&receipt, ":4-4")?, "caught", "{name}: {receipt:#}");
    }
    Ok(())
}

/// Flags may also come from a variable, and two places at once are refused.
#[test]
fn compiler_flags_from_variables_are_seen() -> Outcome<()> {
    let case = |config: &'static str, name: &'static str| Case {
        name,
        manifest: NO_DOCTESTS,
        same: if config.is_empty() {
            &[(
                "tests/t.rs",
                "#[test]\nfn t() { assert_eq!(shop::f(), 3); assert!(cfg!(own)); }\n",
            )]
        } else {
            &[
                (
                    ".cargo/config.toml",
                    "[build]\nrustflags = [\"--cfg\", \"other\"]\n",
                ),
                ("tests/t.rs", "#[test]\nfn t() {}\n"),
            ]
        },
        file: "src/lib.rs",
        old: "pub fn f() -> u32 {\n    let a = 2;\n    let _b = 1;\n    a\n}\n",
        new: "pub fn f() -> u32 {\n    let a = 2; let b = 1;\n    let _b = 1;\n    a + b\n}\n",
        mutants: &[],
    };
    let host = ok(Command::new("rustc").arg("-vV"))?.stdout;
    let host = String::from_utf8_lossy(&host).into_owned();
    let host = host
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .ok_or("no host")?;
    let key = format!(
        "CARGO_TARGET_{}_RUSTFLAGS",
        host.replace('-', "_").to_uppercase()
    );
    let env = [(key.as_str(), "--cfg own -Dwarnings")];
    let shop = case("", "variable").shop()?;
    let (receipt, _) = shop.measure_with("first", &["--only", ":4-4"], &env)?;
    assert_eq!(verdict(&receipt, ":4-4")?, "caught", "{receipt:#}");
    let shop = case("both", "both").shop()?;
    match shop.measure_with("first", &[], &env) {
        Err(why) => assert!(why.contains("choose by setting RUSTFLAGS"), "{why}"),
        Ok((receipt, _)) => return Err(format!("accepted: {receipt:#}")),
    }
    let inline = "--config=target.'cfg(all())'.rustflags=['-Dwarnings']";
    let file = ["--cargo-arg", "--config", "--cargo-arg", "x.toml"];
    for (out, given) in [("inline", &["--cargo-arg", inline][..]), ("file", &file)] {
        match shop.measure(out, given) {
            Err(why) => assert!(why.contains("or use RUSTFLAGS"), "{why}"),
            Ok((receipt, _)) => return Err(format!("accepted: {receipt:#}")),
        }
    }
    Ok(())
}

/// This project's program holds its commit and whether the tree is dirty.
/// Neither may change while the tree goes back and forth.
#[test]
fn a_program_that_holds_its_commit_comes_back() -> Outcome<()> {
    let build = "fn main() {\n    let git = |args: &[&str]| std::process::Command::new(\"git\")\n        \
                 .args(args).output().unwrap().stdout;\n    let text = [git(&[\"rev-parse\", \"HEAD\"]), \
                 git(&[\"status\", \"--porcelain\", \"--untracked-files=no\"])].concat();\n    \
                 let text = String::from_utf8(text).unwrap().replace('\\n', \"_\");\n    \
                 println!(\"cargo:rustc-env=BUILT={text}\");\n}\n";
    let case = Case {
        name: "commit",
        manifest: NO_DOCTESTS,
        same: &[
            ("build.rs", build),
            (
                "tests/t.rs",
                "#[test]\nfn t() { assert!(!shop::built().is_empty()); assert_eq!(shop::f(), 2); }\n",
            ),
        ],
        file: "src/lib.rs",
        old: "pub fn built() -> &'static str { env!(\"BUILT\") }\npub fn f() -> u32 {\n    1\n}\n",
        new: "pub fn built() -> &'static str { env!(\"BUILT\") }\npub fn f() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(receipt["restored"], true);
    assert_eq!(verdict(&receipt, "put the old")?, "caught", "{receipt:#}");
    Ok(())
}

/// Every build of this project holds the time, so the head version never comes
/// back. No command reads an answer from such a receipt.
#[test]
fn a_receipt_whose_head_did_not_come_back_is_refused_everywhere() -> Outcome<()> {
    let build = "fn main() {\n    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();\n    \
                 println!(\"cargo:rustc-env=BUILT={now}\");\n}\n";
    let case = Case {
        name: "time",
        manifest: NO_DOCTESTS,
        same: &[
            ("build.rs", build),
            (
                "tests/t.rs",
                "#[test]\nfn t() { assert!(!shop::built().is_empty()); shop::f(); }\n",
            ),
        ],
        file: "src/lib.rs",
        old: "pub fn built() -> &'static str { env!(\"BUILT\") }\npub fn f() -> u32 {\n    1\n}\n",
        new: "pub fn built() -> &'static str { env!(\"BUILT\") }\npub fn f() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let shop = case.shop()?;
    let refused = "did not come back";
    match shop.measure("first", &[]) {
        Err(why) => {
            assert!(why.contains(refused), "{why}");
            assert!(!why.contains("no test result"), "cards were printed: {why}");
        }
        Ok((receipt, _)) => return Err(format!("accepted: {receipt:#}")),
    }
    let cards = Command::new(env!("CARGO_BIN_EXE_rust-truth"))
        .args(["cards", "--receipt"])
        .arg(shop.0.join("first/receipt.json"))
        .output()
        .map_err(|e| e.to_string())?;
    assert!(!cards.status.success() && cards.stdout.is_empty());
    assert!(String::from_utf8_lossy(&cards.stderr).contains(refused));
    Ok(())
}

/// A name means what it means in the caller's repository, and the caller's git
/// settings do not change the diff.
#[test]
fn revisions_and_diffs_are_the_callers() -> Outcome<()> {
    let shop = Shop::new("names")?;
    // A stale local branch beside a newer remote-tracking one.
    shop.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    shop.git(&["branch", "-f", "-M", "main"])?;
    shop.git(&["checkout", "-q", "--detach"])?;
    // The tool works in a clone, which gets the user's settings, not these.
    let settings = shop.0.join("gitconfig");
    write(&settings, "[diff]\n\tnoprefix = true\n")?;
    let expected = shop.git(&["rev-parse", "HEAD~1"])?.stdout;
    let out = shop.0.join("first");
    ok(Command::new(env!("CARGO_BIN_EXE_rust-truth"))
        .args([
            "run",
            "--base",
            "origin/main",
            "--head",
            "HEAD",
            "--only",
            ":2-2",
            "--repo",
        ])
        .arg(shop.0.join("repo"))
        .arg("--out")
        .arg(&out)
        .arg("--cargo-mutants")
        .arg(shop.0.join("no-mutants"))
        .env("GIT_CONFIG_GLOBAL", &settings)
        .env_remove("CARGO_TARGET_DIR"))?;
    let text = std::fs::read_to_string(out.join("receipt.json")).map_err(|e| e.to_string())?;
    let receipt: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let base = receipt["subject"]["base"].as_str().unwrap_or_default();
    assert_eq!(base, String::from_utf8_lossy(&expected).trim());
    assert_eq!(row(&receipt, 2)?["verdict"], "missed");
    Ok(())
}

/// Coverage sees neither a program that is ended before it writes its counts
/// nor code the compiler runs. Neither is called unrun.
#[test]
#[ignore = "needs the llvm-tools component"]
fn code_that_coverage_cannot_see_is_not_called_unrun() -> Outcome<()> {
    let serve = "#[test]\nfn t() {\n    use std::io::{BufRead, BufReader};\n    \
        let mut child = std::process::Command::new(env!(\"CARGO_BIN_EXE_shop\"))\n        \
        .stdout(std::process::Stdio::piped()).spawn().unwrap();\n    \
        let mut line = String::new();\n    \
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();\n    \
        child.kill().unwrap();\n    child.wait().unwrap();\n    assert_eq!(line, \"3\\n\");\n}\n";
    let main = |x: &str| {
        format!(
            "fn main() {{\n    println!(\"{{}}\", {x});\n    loop {{ std::thread::park(); }}\n}}\n"
        )
    };
    let case = Case {
        name: "server",
        manifest: "",
        same: &[("tests/t.rs", serve)],
        file: "src/main.rs",
        old: &main("3 "),
        new: &main("1 + 2"),
        mutants: &[],
    };
    let (receipt, said) = case.shop()?.measure("first", &["--coverage"])?;
    assert!(said.contains("coverage may be blind there"), "{said}");
    assert_eq!(receipt["coverage"]["state"], "measured", "{receipt:#}");
    let not_run = |receipt: &Value| receipt["lines_not_run"].to_string().contains("not_run");
    assert!(!not_run(&receipt), "{receipt:#}");

    // A program that no test starts leaves no doubt.
    let case = Case {
        name: "unstarted",
        manifest: NO_DOCTESTS,
        same: &[
            ("src/lib.rs", "pub mod idle;\npub fn f() {}\n"),
            ("examples/ex.rs", "fn main() { shop::f(); }\n"),
            ("tests/t.rs", "#[test]\nfn t() { shop::f(); }\n"),
        ],
        file: "src/idle.rs",
        old: "pub fn idle(x: u32) -> u32 {\n    x\n}\n",
        new: "pub fn idle(x: u32) -> u32 {\n    x + 1\n}\n",
        mutants: &[],
    };
    let (receipt, said) = case.shop()?.measure("first", &["--coverage"])?;
    assert!(not_run(&receipt), "{receipt:#}");
    assert!(
        said.contains("Changed code no test runs: src/idle.rs:2-2"),
        "{said}"
    );

    let case = Case {
        name: "const",
        manifest: NO_DOCTESTS,
        same: &[(
            "tests/t.rs",
            "#[test]\nfn t() { assert!(shop::AREA > 0); }\n",
        )],
        file: "src/lib.rs",
        old: "const fn area(x: usize) -> usize {\n    x * x\n}\npub const AREA: usize = area(2);\npub fn idle(x: u32) -> u32 {\n    x\n}\n",
        new: "const fn area(x: usize) -> usize {\n    x * x + 1\n}\npub const AREA: usize = area(2);\npub fn idle(x: u32) -> u32 {\n    x + 1\n}\n",
        mutants: &[(6, "+", "-"), (2, "*", "+")],
    };
    let (receipt, _) = case.shop()?.measure("first", &["--coverage"])?;
    // `2 + 2` is `2 * 2`: the same program, and no gap.
    assert_eq!(
        verdict(&receipt, "line 2")?,
        "no_program_difference",
        "{receipt:#}"
    );
    assert_eq!(verdict(&receipt, "line 6")?, "in_no_test_program");
    let lines = receipt["lines_not_run"].as_array().ok_or("no lines")?;
    let state = |line: u64| {
        lines
            .iter()
            .find(|l| l["line"] == line)
            .map(|l| l["state"].clone())
    };
    assert_eq!(state(2), Some(Value::from("open")), "{receipt:#}");
    assert_eq!(state(6), Some(Value::from("not_run")));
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
    // Without coverage it could also be code that compiles to the same thing.
    assert_eq!(row(&receipt, 6)?["verdict"], "no_program_difference");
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
        vec![(5, "not_run"), (11, "noticed"), (4, "open")],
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

/// The confirmation that a test passes on the head version writes a file. The
/// next version must not see it, whichever comes first. `a` runs before `b`, so on a clean tree it
/// never finds the file.
#[test]
fn a_file_left_by_a_confirmation_does_not_reach_the_next_version() -> Outcome<()> {
    let case = Case {
        name: "left",
        manifest: NO_DOCTESTS,
        same: &[
            (
                "tests/a.rs",
                "#[test]\nfn a() { shop::g(); shop::e(); assert!(!std::path::Path::new(\"left\").exists()); }\n",
            ),
            (
                "tests/b.rs",
                "#[test]\nfn b() { assert_eq!(shop::f(), 2); std::fs::write(\"left\", \"\").unwrap(); }\n",
            ),
        ],
        file: "src/lib.rs",
        old: "pub fn e() -> u32 {\n    1\n}\npub fn f() -> u32 {\n    1\n}\npub fn g() -> u32 {\n    1\n}\n",
        new: "pub fn e() -> u32 {\n    2\n}\npub fn f() -> u32 {\n    2\n}\npub fn g() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(row(&receipt, 2)?["verdict"], "missed", "{receipt:#}");
    assert_eq!(row(&receipt, 5)?["verdict"], "caught", "{receipt:#}");
    assert_eq!(row(&receipt, 8)?["verdict"], "missed", "{receipt:#}");
    Ok(())
}

/// Documentation tests may be the only ones, a failing one must not hide those
/// of the next package, and an example that expects a panic also passes when it
/// meets an alarm.
#[test]
#[ignore = "needs the llvm-tools component"]
fn documentation_tests_stand_on_their_own() -> Outcome<()> {
    let case = Case {
        name: "docs",
        manifest: "[workspace]\nmembers = [\"a_red\"]\n[dependencies]\na_red = { path = \"a_red\" }\n",
        same: &[
            (
                "a_red/Cargo.toml",
                "[package]\nname = \"a_red\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "a_red/src/lib.rs",
                "/// ```\n/// panic!();\n/// ```\npub fn red() {}\n",
            ),
        ],
        file: "src/lib.rs",
        old: "/// ```\n/// assert_eq!(shop::f(), 2);\n/// ```\npub fn f() -> u32 {\n    1\n}\n\
              /// ```should_panic\n/// shop::g(0);\n/// ```\npub fn g(x: u32) {\n    let y = x + 1;\n    assert!(y > 9);\n}\n",
        new: "/// ```\n/// assert_eq!(shop::f(), 2);\n/// ```\npub fn f() -> u32 {\n    2\n}\n\
              /// ```should_panic\n/// shop::g(0);\n/// ```\npub fn g(x: u32) {\n    let y = x + 2;\n    assert!(y > 9);\n}\n",
        mutants: &[],
    };
    let (receipt, said) = case.shop()?.measure(
        "first",
        &["--coverage", "--package", "a_red", "--package", "shop"],
    )?;
    assert_eq!(receipt["tests"]["stable"], 0, "{receipt:#}");
    assert_eq!(row(&receipt, 5)?["verdict"], "caught", "{receipt:#}");
    assert!(!said.contains("no test runs"), "{said}");
    Ok(())
}

/// An example that expects a panic somewhere else in the project does not make
/// a line that nothing runs look doubtful.
#[test]
#[ignore = "needs the llvm-tools component"]
fn an_expected_panic_elsewhere_hides_no_unrun_line() -> Outcome<()> {
    let case = Case {
        name: "elsewhere",
        manifest: "",
        same: &[
            (
                "src/lib.rs",
                "/// ```should_panic\n/// shop::stop();\n/// ```\npub fn stop() { panic!() }\npub mod lone;\n",
            ),
            ("tests/t.rs", "#[test]\nfn t() {}\n"),
        ],
        file: "src/lone.rs",
        old: "pub fn lone(x: u32) -> u32 {\n    x + 1\n}\n",
        new: "pub fn lone(x: u32) -> u32 {\n    x + 2\n}\n",
        mutants: &[],
    };
    let (receipt, said) = case.shop()?.measure("first", &["--coverage"])?;
    assert_eq!(
        receipt["lines_not_run"][0]["state"], "not_run",
        "{receipt:#}"
    );
    assert!(said.contains("no test runs: src/lone.rs:2-2"), "{said}");
    Ok(())
}

#[test]
fn deleted_files_are_named() -> Outcome<()> {
    let shop = Shop::new("deleted")?;
    let repo = shop.0.join("repo");
    write(&repo.join("src/bin/old.rs"), "fn main() {}\n")?;
    shop.commit()?;
    std::fs::remove_file(repo.join("src/bin/old.rs")).map_err(|e| e.to_string())?;
    let source = std::fs::read_to_string(repo.join("src/lib.rs")).map_err(|e| e.to_string())?;
    write(&repo.join("src/lib.rs"), &source.replace("x + 2", "x + 3"))?;
    shop.commit()?;
    let (receipt, _) = shop.measure("first", &[])?;
    assert_eq!(
        receipt["deleted_files"],
        serde_json::json!(["src/bin/old.rs"])
    );
    Ok(())
}

/// The confirmation on the head version runs under the program's own name.
#[test]
fn a_test_that_looks_at_its_own_name_still_counts() -> Outcome<()> {
    let case = Case {
        name: "own-name",
        manifest: NO_DOCTESTS,
        same: &[(
            "tests/t.rs",
            "#[test]\nfn t() {\n    assert!(std::env::current_exe().unwrap().extension().is_none());\n    assert_eq!(shop::f(), 2);\n}\n",
        )],
        file: "src/lib.rs",
        old: "pub fn f() -> u32 {\n    1\n}\n",
        new: "pub fn f() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let (receipt, _) = case.shop()?.measure("first", &[])?;
    assert_eq!(row(&receipt, 2)?["verdict"], "caught", "{receipt:#}");
    Ok(())
}

/// Another compiler setting can make an old test fail for the wrong version.
/// No test got better, so that is no repair.
#[test]
fn a_changed_compiler_setting_is_no_repair() -> Outcome<()> {
    let case = Case {
        name: "setting",
        manifest: NO_DOCTESTS,
        same: &[(
            "tests/t.rs",
            "#[test]\nfn t() {\n    assert!(shop::f() > 0);\n    assert!(!cfg!(strict) || shop::f() == 2);\n}\n",
        )],
        file: "src/lib.rs",
        old: "pub fn f() -> u32 {\n    1\n}\n",
        new: "pub fn f() -> u32 {\n    2\n}\n",
        mutants: &[],
    };
    let shop = case.shop()?;
    let (before, _) = shop.measure_with("first", &[], &[("RUSTFLAGS", "")])?;
    let (after, _) = shop.measure_with("second", &[], &[("RUSTFLAGS", "--cfg strict")])?;
    assert_eq!(row(&before, 2)?["verdict"], "missed", "{before:#}");
    assert_eq!(row(&after, 2)?["verdict"], "caught", "{after:#}");
    let refused = shop.repair()?;
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(why.contains("differ in /build/environment"), "{why}");
    Ok(())
}
