//! A `?` or `return` inside a closure leaves only that closure, so the
//! assertions outside it still run (#23518).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn weight(n: u32) -> u32 {\n    n * 3\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the edit from `n * 2` to `n * 3` in `weight` reads `exposed` with
/// `body` as the test. `each` runs its closure for some numbers and hands on
/// the first error.
fn exposed(body: &str) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-exit-in-closure-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!(
        "use scale::weight;\n\nfn each(mut run: impl FnMut(u32) -> Result<(), String>) -> Result<(), String> {{\n    for n in 0..3 {{\n        run(n)?;\n    }}\n    Ok(())\n}}\n\n#[test]\nfn weighs() -> Result<(), String> {{\n{body}\n    Ok(())\n}}\n"
    );
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"scale\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", OWNER),
        ("tests/weighs.rs", test.as_str()),
        (
            "change.diff",
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    n * 2\n+    n * 3\n",
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

#[test]
fn an_exit_of_another_closure_leaves_the_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for body in [
        "    assert_eq!(weight(4), 12);",
        // The closure runs before the assertion, or after it.
        "    each(|n| { std::fs::metadata(n.to_string()).map_err(|e| e.to_string())?; Ok(()) }).ok();\n    assert_eq!(weight(4), 12);",
        "    assert_eq!(weight(4), 12);\n    each(|n| { if n > 1 { return Err(String::new()); } Ok(()) }).ok();",
        "    each(|n| { if n > 1 { return Ok(()); } assert_eq!(n, 0); Ok(()) }).ok();\n    assert_eq!(weight(4), 12);",
        // The result is bound first.
        "    let found = weight(4);\n    each(|n| { \"1\".parse::<u32>().map_err(|e| e.to_string())?; let _ = n; Ok(()) })?;\n    assert_eq!(found, 12);",
        // A nested closure.
        "    each(|n| { let f = |m: u32| { if m > n { return 1; } 0 }; f(3); Ok(()) })?;\n    assert_eq!(weight(4), 12);",
    ] {
        if !exposed(body)? {
            lost.push(body);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn an_exit_that_may_skip_the_comparison_gives_no_credit() -> Result<(), String> {
    let mut credited = Vec::new();
    for body in [
        // The closure holds the assertion.
        "    each(|n| { if n > 0 { return Ok(()); } assert_eq!(weight(4), 12); Ok(()) })?;",
        "    let check = || { return; #[allow(unreachable_code)] assert_eq!(weight(4), 12); };\n    check();",
        "    let check = |n: u32, want: u32| { if want > 0 { return; } assert_eq!(weight(n), want); };\n    check(4, 12);",
        "    std::thread::scope(|_| { if true { return; } assert_eq!(weight(4), 12); });",
        "    [(4, 12)].iter().for_each(|(n, want)| { if *n > 3 { return; } assert_eq!(weight(*n), *want); });",
        "    std::thread::spawn(|| { if true { return; } assert_eq!(weight(4), 12); }).join().unwrap();",
        "    each(|n| { let f = || { if n < 9 { return; } assert_eq!(weight(4), 12); }; f(); Ok(()) })?;",
        // The test itself leaves first.
        "    each(|n| { if n > 1 { return Err(String::new()); } Ok(()) }).ok();\n    if true { return Ok(()); }\n    assert_eq!(weight(4), 12);",
        // The closure ends the whole program.
        "    let stop = || -> u32 { if true { std::process::exit(0); } return 1; };\n    stop();\n    assert_eq!(weight(4), 12);",
        "    use std::process::abort as halt;\n    let stop = |n: u32| { if n > 3 { return; } halt(); };\n    stop(1);\n    assert_eq!(weight(4), 12);",
        "    fn quit() { std::process::exit(0) }\n    let stop = |n: u32| { if n > 3 { return; } quit(); };\n    stop(1);\n    assert_eq!(weight(4), 12);",
        // The closure leaves before it asks the owner.
        "    let ask = |n: u32| { if n > 3 { return 12; } weight(n) };\n    assert_eq!(ask(4), 12);",
        "    let ask = |n: u32| { if n > 3 { return 12; } weight(n) };\n    let got = ask(4);\n    assert_eq!(got, 12);",
        "    let got = (|| { if true { return 12; } weight(4) })();\n    assert_eq!(got, 12);",
        "    let got = (|| -> Option<u32> { None::<u32>?; Some(weight(4)) })().unwrap_or(12);\n    assert_eq!(got, 12);",
        "    let got = Some(4).map(|n| { if n > 3 { return 12; } weight(n) }).unwrap();\n    assert_eq!(got, 12);",
        "    let mut got = 12;\n    each(|n| { if n < 9 { return Ok(()); } got = weight(n); Ok(()) })?;\n    assert_eq!(got, 12);",
        "    let got: Vec<u32> = [4].iter().map(|n| { if *n > 3 { return 12; } weight(*n) }).collect();\n    assert_eq!(got, [12]);",
        // The rows of a table come from such a closure.
        "    let ask = |n: u32| { if n > 3 { return 12; } weight(n) };\n    for (got, want) in [(ask(4), 12)] { assert_eq!(got, want); }",
    ] {
        if exposed(body)? {
            credited.push(body);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
