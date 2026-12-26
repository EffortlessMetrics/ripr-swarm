//! #21085: a function that returns a record kept `exposed` for a test whose
//! input gives the asserted part the same value on both versions. #21486: so
//! did an owner with a `let`, an early `return` or a loop.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(std::path::PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the line of `lib` that spells `new`, which spelled `old` before,
/// reads `exposed` under one test with the body `test`.
fn exposed(lib: &str, (old, new): (&str, &str), test: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("ripr-both-versions-{}-{sequence}", std::process::id());
    let repo = TempRepo(std::env::temp_dir().join(name));
    std::fs::create_dir(&repo.0).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        let path = repo.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    let at = lib
        .lines()
        .position(|line| line.contains(new))
        .ok_or("no changed line")?;
    let count = lib.lines().count();
    let mut hunk = format!("@@ -1,{count} +1,{count} @@\n");
    for (index, line) in lib.lines().enumerate() {
        if index == at {
            hunk += &format!("-{}\n+{line}\n", line.replace(new, old));
        } else {
            hunk += &format!(" {line}\n");
        }
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write(
        "tests/it.rs",
        &format!(
            "{}\n#[test]\nfn checks() {{\n    {test}\n}}\n",
            imports(lib)
        ),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk}"
        ),
    )?;
    let findings: Vec<_> = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings
    .into_iter()
    .filter(|finding| finding.probe.location.line == at + 1)
    .collect();
    if findings.is_empty() {
        return Err(format!("no finding on the changed line of {lib}"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

/// One `use` for each public item, as a glob import names none of them.
fn imports(lib: &str) -> String {
    lib.lines()
        .filter_map(|line| {
            let item = line
                .strip_prefix("pub struct ")
                .or_else(|| line.strip_prefix("pub fn "))?;
            let name: String = item
                .chars()
                .take_while(|character| character.is_alphanumeric() || *character == '_')
                .collect();
            Some(format!("use app::{name};\n"))
        })
        .collect()
}

const ROW: &str = "#[derive(Debug, Clone, PartialEq)]\npub struct Row { pub total: i32 }\n";

fn owner(before: &str, signature: &str, body: &str) -> String {
    format!("{ROW}\n{before}\npub fn f({signature} {{\n    {body}\n}}\n")
}

/// Each spelling of the owner beside a test on which both versions agree and
/// one that tells them apart.
#[test]
fn an_agreeing_input_is_not_exposed_and_a_separating_one_is() -> Result<(), String> {
    let plain = "a: i32, b: i32) -> Row";
    let read = (
        "assert_eq!(f(11, 0).total, 11);",
        "assert_eq!(f(11, 22).total, 33);",
    );
    for (lib, change, (agrees, separates)) in [
        (
            owner("", plain, "Row { total: a + b }"),
            ("a - b", "a + b"),
            (
                "let Row { total } = f(11, 0);\n    assert_eq!(total, 11);",
                "let Row { total } = f(11, 22);\n    assert_eq!(total, 33);",
            ),
        ),
        (
            owner("", plain, "Row { total: a + b }"),
            ("a - b", "a + b"),
            (
                "let mut v = f(11, 0);\n    v.total += 1;\n    assert_eq!(v.total, 12);",
                "let mut v = f(11, 22);\n    v.total += 1;\n    assert_eq!(v.total, 34);",
            ),
        ),
        (
            owner(
                "",
                "a: i32, b: i32) -> Result<Row, String>",
                "Ok(Row { total: a + b })",
            ),
            ("a - b", "a + b"),
            (
                "assert_eq!(f(11, 0).unwrap().total, 11);",
                "assert_eq!(f(11, 22).unwrap().total, 33);",
            ),
        ),
        (
            owner("", plain, "Row { total: a + b }"),
            ("a - b", "a + b"),
            (
                "assert_eq!(f(f(11, 0).total, 0).total, 11);",
                "assert_eq!(f(f(11, 1).total, 0).total, 12);",
            ),
        ),
        (
            owner("", plain, "return Row { total: a + b };"),
            ("a - b", "a + b"),
            read,
        ),
        (
            owner(
                "fn id(x: i32) -> i32 {\n    x\n}\n",
                plain,
                "Row { total: id(a) + b }",
            ),
            ("id(a) - b", "id(a) + b"),
            read,
        ),
        (
            owner(
                "const ZERO: i32 = 0;\n",
                plain,
                "Row { total: a + b + ZERO }",
            ),
            ("a - b", "a + b"),
            read,
        ),
        (
            owner(
                "pub struct P { pub x: i32 }\n",
                "p: P, b: i32) -> Row",
                "Row { total: p.x + b }",
            ),
            ("p.x - b", "p.x + b"),
            (
                "assert_eq!(f(P { x: 11 }, 0).total, 11);",
                "assert_eq!(f(P { x: 11 }, 22).total, 33);",
            ),
        ),
        (
            owner(
                "",
                "a: u8, b: i32) -> Row",
                "Row { total: i32::from(a) + b }",
            ),
            ("(a) - b", "(a) + b"),
            read,
        ),
        (
            owner("", plain, "Row { total: (a + b) as u8 as i32 }"),
            ("a - b", "a + b"),
            read,
        ),
    ] {
        assert!(!exposed(&lib, change, agrees)?, "{lib}{agrees}");
        assert!(exposed(&lib, change, separates)?, "{lib}{separates}");
    }
    Ok(())
}

/// What decides the outcome is not read, so the test keeps its credit.
#[test]
fn a_test_that_is_not_evaluated_keeps_its_credit() -> Result<(), String> {
    let lib = owner("", "a: i32, b: i32) -> Row", "return Row { total: a + b };");
    for test in [
        // Another call of the test tells the versions apart.
        "assert_eq!(f(11, 0).total, 11);\n    assert_eq!(f(11, 22).total, 33);",
        // `std::process::id()` is not read.
        "assert_eq!(f(11, std::process::id() as i32 * 0 + 22).total, 33);",
    ] {
        assert!(exposed(&lib, ("a - b", "a + b"), test)?, "{test}");
    }
    // `a + b` and `b + a` agree everywhere: no test could tell them apart.
    assert!(exposed(
        &lib,
        ("b + a", "a + b"),
        "assert_eq!(f(11, 0).total, 11);"
    )?);
    // The second test calls `add` without its name.
    let lib = "pub struct M { pub c: u8 }\nimpl std::ops::Add for M {\n    type Output = M;\n    fn add(self, o: M) -> M {\n        M { c: self.c * 3 + o.c }\n    }\n}\n";
    let test = "assert_eq!(M { c: 0 }.add(M { c: 1 }).c, 1);\n}\nuse std::ops::Add;\n#[test]\nfn separates() {\n    assert_eq!((M { c: 1 } + M { c: 1 }).c, 4);";
    assert!(exposed(lib, ("c * 2", "c * 3"), test)?);
    Ok(())
}

/// The old version read another constant, so the source of today does not say
/// what it returned.
#[test]
fn a_constant_that_the_diff_moves_is_not_read() -> Result<(), String> {
    let lib = "pub struct Row { pub total: i32 }\nconst BASE: i32 = 1;\npub fn f(a: i32, b: i32) -> Row { return Row { total: a + b + BASE }; }\n";
    assert!(exposed(
        lib,
        ("a - b", "a + b"),
        "assert_eq!(f(11, 0).total, 12);"
    )?);
    Ok(())
}

// #21486: an owner with an early `return`, a `let` or a loop.

const EARLY: &str = "pub fn f(a: i32, n: i32) -> i32 {
    if CHANGED {
        return 0;
    }
    a * n
}
";
const TOTAL: &str = "pub fn f(a: i32, n: i32) -> i32 {
    let total = a + n;
    if CHANGED { 5 } else { total }
}
";
const SUM: &str = "pub fn f(n: u32) -> u32 {
    let mut sum = 0;
    for i in 0..n {
        if CHANGED {
            sum += i;
        }
    }
    sum
}
";

#[test]
fn a_test_on_which_both_versions_agree_is_not_credited() -> Result<(), String> {
    for (owner, change, assertion) in [
        (EARLY, ("n >= 5", "n > 5"), "assert_eq!(f(0, 5), 0);"),
        (
            TOTAL,
            ("total > 6", "total > 5"),
            "assert_eq!(f(1, 0), 1);\n    assert_eq!(f(1, 4), 5);",
        ),
        (SUM, ("i > 3", "i >= 3"), "assert_eq!(f(3), 0);"),
        // Limits above the fixed inputs that the comparison tries.
        (EARLY, ("n >= 50", "n > 50"), "assert_eq!(f(0, 50), 0);"),
        (
            TOTAL,
            ("total > 51", "total > 50"),
            "assert_eq!(f(1, 0), 1);\n    assert_eq!(f(1, 4), 5);",
        ),
    ] {
        let lib = owner.replace("CHANGED", change.1);
        assert!(!exposed(&lib, change, assertion)?, "{lib}{assertion}");
    }
    Ok(())
}

#[test]
fn a_test_on_which_they_differ_keeps_its_credit() -> Result<(), String> {
    for (owner, change, assertion) in [
        (EARLY, ("n >= 5", "n > 5"), "assert_eq!(f(1, 5), 5);"),
        (
            EARLY,
            ("n >= 5", "n > 5"),
            "assert_eq!(f(0, 5), 0);\n    assert_eq!(f(2, 5), 10);",
        ),
        // A call the run refuses leaves the reading as it was.
        (
            "pub fn f(a: i32, n: i32) -> i32 {
    let base = a.abs();
    if CHANGED {
        return 0;
    }
    base * n
}
",
            ("n >= 5", "n > 5"),
            "assert_eq!(f(1, 5), 5);",
        ),
    ] {
        let lib = owner.replace("CHANGED", change.1);
        assert!(exposed(&lib, change, assertion)?, "{lib}{assertion}");
    }
    Ok(())
}
