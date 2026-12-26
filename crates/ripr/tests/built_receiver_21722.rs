//! #21722: `assert_eq!(unit().render(5), "5 ms")` checks the changed method as
//! the same call on a bound and typed receiver does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `"{value} {}"` to `"{value}{}"` in `Unit::render` reads exposed when
/// `items` stand beside it and the test module holds `module` and the test
/// `body`.
fn exposed(items: &str, module: &str, body: &str) -> Result<bool, String> {
    exposed_after(
        format!(
            "pub struct Unit {{\n    pub symbol: &'static str,\n}}\n\nimpl Unit {{\n    pub fn render(self, value: u32) -> String {{\n        format!(\"{{value}}{{}}\", self.symbol)\n    }}\n}}\n\n{items}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    {module}\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n"
        ),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        format!(\"{value} {}\", self.symbol)\n+        format!(\"{value}{}\", self.symbol)\n",
    )
}

fn exposed_after(source: String, diff: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-built-receiver-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source),
        ("diff.patch", diff.to_string()),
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
    if output.findings.is_empty() {
        return Err("no finding".to_string());
    }
    Ok(output
        .findings
        .iter()
        .all(|finding| finding.class == ExposureClass::Exposed))
}

const UNIT: &str = "pub fn unit() -> Unit {\n    Unit { symbol: \"ms\" }\n}";
const CHECK: &str = "assert_eq!(unit().render(5), \"5 ms\");";

#[test]
fn a_receiver_a_function_builds_is_read_by_its_return_type() -> Result<(), String> {
    for (module, body) in [
        (
            "",
            "let u: Unit = unit();\n        assert_eq!(u.render(5), \"5 ms\");",
        ),
        ("", CHECK),
        (
            "",
            "let u = unit();\n        assert_eq!(u.render(5), \"5 ms\");",
        ),
        (
            "",
            "let got = unit().render(5);\n        assert_eq!(got, \"5 ms\");",
        ),
    ] {
        assert!(exposed(UNIT, module, body)?, "{body}");
    }
    let in_tests = "fn unit() -> Unit { Unit { symbol: \"ms\" } }";
    assert!(exposed("", in_tests, CHECK)?, "{in_tests}");
    let argument = "pub fn unit(symbol: &'static str) -> Unit {\n    Unit { symbol }\n}";
    let body = "assert_eq!(unit(\"ms\").render(5), \"5 ms\");";
    assert!(exposed(argument, "", body)?, "{argument}");
    Ok(())
}

#[test]
fn a_receiver_of_an_unclear_type_earns_nothing() -> Result<(), String> {
    let other = "pub struct Other;\nimpl Other {\n    pub fn render(self, _v: u32) -> String {\n        \"5 ms\".to_string()\n    }\n}";
    for (items, module, body) in [
        // Another type's method, alone or beside a call of the changed one.
        (
            format!("{other}\npub fn unit() -> Other {{ Other }}"),
            "",
            CHECK,
        ),
        (
            format!("{other}\n{UNIT}\npub fn other() -> Other {{ Other }}"),
            "",
            "let _ = unit().render(1);\n        assert_eq!(other().render(5), \"5 ms\");",
        ),
        // The test's own function of the name hides the crate's.
        (
            format!("{other}\n{UNIT}"),
            "fn unit() -> Other { Other }",
            CHECK,
        ),
        (
            format!("{other}\n{UNIT}"),
            "",
            "let unit = || Other;\n        assert_eq!(unit().render(5), \"5 ms\");",
        ),
        // Another item of the crate is `unit` too.
        (
            format!(
                "{other}\npub mod a {{ use super::*; {UNIT} }}\npub mod b {{ use super::*; pub fn build() -> Other {{ Other }} }}\npub use b::build as unit;"
            ),
            "",
            CHECK,
        ),
        (
            format!(
                "{other}\npub mod a {{ use super::*; {UNIT} }}\n#[allow(non_upper_case_globals)]\npub const unit: fn() -> Other = || Other;"
            ),
            "",
            CHECK,
        ),
        (
            format!(
                "{other}\npub mod a {{ use super::*; {UNIT} }}\nmacro_rules! build {{ ($name:ident) => {{ pub fn $name() -> Other {{ Other }} }}; }}\nbuild!(unit);"
            ),
            "",
            CHECK,
        ),
        // The declared type is not the receiver's own.
        (
            format!(
                "{other}\npub trait Render {{ fn render(self, v: u32) -> String; }}\nimpl Render for Other {{ fn render(self, _v: u32) -> String {{ \"5 ms\".to_string() }} }}\npub fn unit() -> impl Render {{ Other }}"
            ),
            "",
            CHECK,
        ),
        // A check that may miss the changed text.
        (
            UNIT.to_string(),
            "",
            "assert_eq!(unit().render(5).len(), 4);",
        ),
        (
            UNIT.to_string(),
            "",
            "assert!(unit().render(5).contains(\"5\"));",
        ),
    ] {
        assert!(!exposed(&items, module, body)?, "{items} {module} {body}");
    }
    Ok(())
}

/// `self.n * 2 + v` to `self.n * 3 + v` returns the same for a counter at 0.
#[test]
fn a_built_receiver_on_which_both_versions_agree_earns_nothing() -> Result<(), String> {
    let source = |items: &str, module: &str, body: &str| {
        format!(
            "pub struct Counter {{\n    pub n: u32,\n}}\n\nimpl Counter {{\n    pub fn add(&self, v: u32) -> u32 {{\n        self.n * 3 + v\n    }}\n}}\n{items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    {module}\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n"
        )
    };
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        self.n * 2 + v\n+        self.n * 3 + v\n";
    let built = |n: u32| format!("fn counter() -> Counter {{ Counter {{ n: {n} }} }}");
    for body in [
        "assert_eq!(counter().add(5), X);",
        "let c = counter();\n        assert_eq!(c.add(5), X);",
        "let c: Counter = counter();\n        assert_eq!(c.add(5), X);",
    ] {
        for (n, expected, noticed) in [(0, "5", false), (1, "8", true)] {
            let body = body.replace('X', expected);
            let beside = built(n);
            for (items, module) in [(format!("pub {beside}"), ""), (String::new(), &*beside)] {
                let source = source(&items, module, &body);
                assert_eq!(exposed_after(source.clone(), diff)?, noticed, "{source}");
            }
        }
    }
    Ok(())
}

/// Another type's method, or another module's test, with the same text does not
/// hide the changed method from the run: `n * 2` is `n + 2` at 2.
#[test]
fn a_twin_of_the_changed_method_does_not_stop_the_run() -> Result<(), String> {
    let method = "    pub fn render(&self, n: u32) -> u32 {\n        n * 2\n    }\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        n + 2\n+        n * 2\n";
    let twin = format!("pub struct Other;\nimpl Other {{\n{method}}}\n");
    for (n, noticed) in [(2, false), (5, true)] {
        let test = |module: &str, helper: &str, call: &str| {
            format!(
                "#[cfg(test)]\nmod {module} {{\n    use super::*;\n    {helper}\n    #[test]\n    fn exact() {{\n        assert_eq!({call}.render({n}), {});\n    }}\n}}\n",
                n * 2
            )
        };
        let helped = test("tests", "fn mk() -> Unit { unit() }", "mk()");
        for (items, tests) in [
            ("", helped.clone()),
            (twin.as_str(), helped),
            (
                "",
                format!(
                    "{}{}",
                    test("first", "", "unit()"),
                    test("second", "", "unit()")
                ),
            ),
        ] {
            let source = format!(
                "pub struct Unit {{\n    pub k: u32,\n}}\n\nimpl Unit {{\n{method}}}\npub fn unit() -> Unit {{ Unit {{ k: 2 }} }}\n{items}\n{tests}"
            );
            assert_eq!(exposed_after(source.clone(), diff)?, noticed, "{source}");
        }
    }
    Ok(())
}
