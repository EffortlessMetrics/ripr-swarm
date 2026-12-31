//! A function handed by its name to a standard method that runs it, as in
//! `v.iter().map(price)`, is called there (#22144). Before, a change in `price`
//! read "no static test path" although a test runs it.

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("start git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The class and the related tests of the change from `n * 3` to `n * 2` in
/// `source`, with one integration test of `body`.
fn reading(name: &str, source: &str, body: &str) -> Result<(String, Vec<String>), String> {
    let root = std::env::temp_dir().join(format!("ripr-22144-{name}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).map_err(|error| error.to_string())?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &source.replace("n * 2", "n * 3"))?;
    write(
        "tests/sum.rs",
        &format!("use shop::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n"),
    )?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", source)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", ".", "--json"])
        .current_dir(&root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{error}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
    })?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{name}: {} findings", findings.len()));
    };
    let class = finding["classification"].as_str().ok_or("no class")?;
    let tests = finding["related_tests"].as_array().ok_or("no tests")?;
    Ok((
        class.to_string(),
        tests
            .iter()
            .filter_map(|test| test["name"].as_str())
            .map(str::to_string)
            .collect(),
    ))
}

const PRICE: &str = "fn price(n: &u32) -> u32 {\n    n * 2\n}\n";

/// Through a public function, bare or as `Self::price`, and in the test.
#[test]
fn a_test_that_runs_a_function_through_an_adapter_is_related() -> Result<(), String> {
    let free = format!(
        "pub fn total(v: &[u32]) -> u32 {{\n    v.iter()\n        .map(price)\n        .sum()\n}}\n{PRICE}"
    );
    let typed = format!(
        "pub struct Cart;\nimpl Cart {{\n    pub fn total(v: &[u32]) -> u32 {{\n        v.iter().map(Self::price).sum()\n    }}\n    {PRICE}}}\n"
    );
    let public = format!("pub {PRICE}");
    for (name, source, body, expected) in [
        (
            "free",
            &free,
            "assert_eq!(total(&[1, 2]), 6);",
            "infection_unknown",
        ),
        (
            "typed",
            &typed,
            "assert_eq!(Cart::total(&[1, 2]), 6);",
            "propagation_unknown",
        ),
        (
            "direct",
            &public,
            "assert_eq!([1, 2].iter().map(price).sum::<u32>(), 6);",
            "static_unknown",
        ),
    ] {
        let (class, tests) = reading(name, source, body)?;
        assert_eq!(tests, ["t"], "{name}: {class}");
        // The adapter supplies the argument, so the relation alone is no
        // credit: the test could run `price` where both versions agree.
        assert_eq!(class, expected, "{name}");
    }
    Ok(())
}

/// A parameter of that name is another function, and a method that ripr does
/// not know to run its argument may only store it.
#[test]
fn a_name_that_no_adapter_runs_stays_without_a_path() -> Result<(), String> {
    let parameter = format!(
        "pub fn total(v: &[u32], price: fn(&u32) -> u32) -> u32 {{\n    v.iter().map(price).sum()\n}}\npub {PRICE}"
    );
    let stored = format!(
        "pub struct Shop(Option<fn(&u32) -> u32>);\nimpl Shop {{\n    fn keep(mut self, f: fn(&u32) -> u32) -> Self {{\n        self.0 = Some(f);\n        self\n    }}\n}}\npub fn total(v: &[u32]) -> usize {{\n    let _shop = Shop(None).keep(price);\n    v.len()\n}}\n{PRICE}"
    );
    for (name, source, body) in [
        (
            "parameter",
            &parameter,
            "assert_eq!(total(&[1, 2], |n| n * 2), 6);",
        ),
        ("stored", &stored, "assert_eq!(total(&[1, 2]), 2);"),
    ] {
        let (class, tests) = reading(name, source, body)?;
        assert_eq!(
            (class.as_str(), tests),
            ("no_static_path", vec![]),
            "{name}"
        );
    }
    Ok(())
}
