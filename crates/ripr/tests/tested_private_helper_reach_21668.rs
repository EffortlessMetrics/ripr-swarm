//! A private function whose tests enter it through two public functions, or
//! through a call that names its types, is reached (#21668, from glob-match).
//! Each case is a small crate with its tests in the same file, and one changed
//! line in the private function.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-tested-private-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class, the reach and the names of the related tests of the finding on
/// the `changed` line, which was `before`.
fn finding(source: &str, before: &str, changed: &str) -> Result<(String, String, String), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n",
    )?;
    scratch.write("src/lib.rs", source)?;
    let at = source.lines().position(|line| line == changed);
    let at = at.ok_or("the changed line is in the source")? + 1;
    scratch.write(
        "change.diff",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at} +{at} @@\n-{before}\n+{changed}\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let rendered = render_check(&output, &OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("findings")?;
    let found = findings
        .iter()
        .find(|finding| finding["probe"]["line"] == at)
        .ok_or_else(|| format!("no finding: {rendered}"))?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let tests = found["related_tests"].as_array().into_iter().flatten();
    let names = tests
        .map(|test| format!("{}:{}", text(&test["name"]), text(&test["relation_reason"])))
        .collect::<Vec<_>>();
    Ok((
        text(&found["classification"]),
        text(&found["ripr"]["reach"]["state"]),
        names.join(" "),
    ))
}

/// `internal` behind two public functions, with these tests.
fn two_entries(tests: &str) -> String {
    format!(
        "pub fn starts_bang(s: &str) -> usize {{
    internal(s, None)
}}
fn internal<'a>(s: &str, extra: Option<&'a mut Vec<u8>>) -> usize {{
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() || b[i] == b'!' {{
        i += 1;
    }}
    let _ = extra;
    i
}}
pub fn second(s: &str) -> usize {{
    internal(s, None)
}}
#[cfg(test)]
mod tests {{
    use super::*;
{tests}}}
"
    )
}

const FIRST: &str =
    "    #[test]\n    fn t() {\n        assert_eq!(starts_bang(\"!!a\"), 2);\n    }\n";
const SECOND: &str = "    #[test]\n    fn u() {\n        assert_eq!(second(\"!\"), 1);\n    }\n";

#[test]
fn a_test_of_a_second_entry_does_not_take_reach_away() -> Result<(), String> {
    let read = |tests: &str| {
        finding(
            &two_entries(tests),
            "    while i < b.len() && b[i] == b'!' {",
            "    while i < b.len() || b[i] == b'!' {",
        )
    };
    let (alone, reach, related) = read(FIRST)?;
    assert_eq!((&*reach, &*related), ("yes", "t:helper_owner_call"));
    for tests in [format!("{FIRST}{SECOND}"), format!("{SECOND}{FIRST}")] {
        let (class, reach, related) = read(&tests)?;
        assert_eq!(class, alone);
        assert_eq!(reach, "yes");
        assert!(related.contains("t:helper_owner_call"), "{related}");
    }
    // No test runs either entry.
    let (_, reach, related) =
        read("    #[test]\n    fn v() {\n        assert_eq!(1, 1);\n    }\n")?;
    assert_ne!(reach, "yes", "{related}");
    Ok(())
}

/// Two entries that pass different values: a boundary that only one of them
/// meets is not read as met.
#[test]
fn reach_through_two_entries_binds_no_value() -> Result<(), String> {
    let source = "fn is_bulk(qty: u32) -> bool {
    qty > 10
}
pub fn ten() -> bool {
    is_bulk(10)
}
pub fn nine() -> bool {
    is_bulk(9)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert!(!ten());
    }
    #[test]
    fn u() {
        assert!(!nine());
    }
}
";
    let (class, reach, _) = finding(source, "    qty >= 10", "    qty > 10")?;
    assert_eq!(reach, "yes");
    assert_ne!(class, "exposed");
    Ok(())
}

#[test]
fn a_call_that_names_its_types_reaches_like_the_plain_call() -> Result<(), String> {
    let read = |call: &str| {
        let source = format!(
            "fn add<T: Into<u16>>(x: T) -> u16 {{
    x.into() - 48
}}
fn my_add<T: Into<u16>>(x: T) -> u16 {{
    x.into()
}}
pub fn entry(x: u8) -> u16 {{
    {call}
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{
        assert_eq!(entry(50), 98);
    }}
}}
"
        );
        finding(&source, "    x.into() + 48", "    x.into() - 48")
    };
    let plain = read("add(x)")?;
    assert_eq!(plain.0, "exposed");
    assert_eq!(plain.2, "t:helper_owner_call");
    assert_eq!(read("add::<u8>(x)")?, plain);
    assert_eq!(read("self::add::<u8>(x)")?, read("self::add(x)")?);
    // Another function, whose name ends like this one.
    let other = read("my_add::<u8>(x)")?;
    assert_ne!(other.1, "yes", "{other:?}");
    Ok(())
}
