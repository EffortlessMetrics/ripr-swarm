//! #21779: a macro among a call's arguments does not hide the method that an
//! assertion calls.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CART: &str = "pub struct Cart { items: Vec<u32> }\nimpl Cart {\n    pub fn new(items: Vec<u32>) -> Self { Cart { items } }\n    pub fn total(&self) -> u32 {\n        self.items.iter().sum::<u32>() + @\n    }\n    pub fn with(&self, more: &[u32]) -> u32 {\n        more.iter().sum::<u32>() + 1\n    }\n}\n";
const RIVAL: &str = "pub struct Other;\nimpl Other {\n    pub fn new(_: Vec<u32>) -> Self { Other }\n    pub fn total(&self) -> u32 { 4 }\n}\nmacro_rules! mk { () => { use Other as Cart; } }\n";

/// The class of the changed line of `CART` (`+ 0` to `+ 1`) under a test in
/// the file's own module whose body is `body`, with `beside` in the file.
fn class(changed: &str, body: &str, beside: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-macro-argument-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (new, old) = (CART.replace('@', "1"), changed.replace("+ 1", "+ 0"));
    let line = 1 + new
        .lines()
        .position(|line| line == changed)
        .ok_or("the changed line is not in the source")?;
    let source = format!(
        "{new}{beside}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn sums() {{\n        {body}\n    }}\n}}\n"
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{changed}\n"
            ),
        ),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        findings => Err(format!("{} findings for {body}", findings.len())),
    }
}

const TOTAL: &str = "        self.items.iter().sum::<u32>() + 1";
const WITH: &str = "        more.iter().sum::<u32>() + 1";

#[test]
fn a_macro_argument_leaves_the_method_call_readable() -> Result<(), String> {
    for (changed, body) in [
        (
            TOTAL,
            "assert_eq!(Cart::new(Vec::from([1, 2])).total(), 4);",
        ),
        (TOTAL, "assert_eq!(Cart::new(vec![1, 2]).total(), 4);"),
        (
            WITH,
            "let cart = Cart::new(Vec::new());\nassert_eq!(cart.with(&vec![1, 2]), 4);",
        ),
    ] {
        assert_eq!(class(changed, body, "")?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_macro_that_may_declare_the_type_keeps_the_call_open() -> Result<(), String> {
    for body in [
        "assert_eq!(Other::new(vec![1, 2]).total(), 4);",
        "assert_eq!({ mk!(); Cart::new(vec![1, 2]).total() }, 4);",
        "assert_eq!({ mk! {} Cart::new(vec![1, 2]).total() }, 4);",
    ] {
        assert_eq!(
            class(TOTAL, body, RIVAL)?,
            ExposureClass::ReachableUnrevealed,
            "{body}"
        );
    }
    Ok(())
}
