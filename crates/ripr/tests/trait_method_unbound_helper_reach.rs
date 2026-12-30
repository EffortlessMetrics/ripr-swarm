//! Public-API controls for a changed private helper that a standard-trait
//! method calls through a call the helper chain does not bind (#20999).
//!
//! `"ab".parse::<D>()` runs `D::from_str`, which builds `let d = D { .. }` and
//! calls `d.is_valid()`. No test spells either name and the chain has no hop,
//! so the finding read `no_static_path` while a test caught the edit. Reach is
//! undecided there, as it already is when `from_str` calls a free function.
//! The controls keep a helper nothing dispatches to at `no_static_path`.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NEW_LINE: &str = "        self.day < 5 && self.day > 0";
const OLD_LINE: &str = "        self.day < 5 || self.day > 0";

const LIB: &str = "mod date;
mod other;
pub use date::D;

pub fn open(s: &str) -> bool {
    s.parse::<D>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_an_empty_text() {
        assert!(open(\"ab\"));
        assert!(!open(\"\"));
    }
}
";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The findings of the changed `is_valid` line beside `callers`.
fn findings(callers: &str, other: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-trait-method-helper-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    let date = format!(
        "pub struct D {{\n    day: u8,\n}}\n\nimpl D {{\n    fn is_valid(&self) -> bool {{\n{NEW_LINE}\n    }}\n}}\n\n{callers}"
    );
    let line = date
        .lines()
        .position(|line| line == NEW_LINE)
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in the source")?;
    let diff = format!(
        "diff --git a/src/date.rs b/src/date.rs\nindex 1111111..2222222 100644\n--- a/src/date.rs\n+++ b/src/date.rs\n@@ -{line},1 +{line},1 @@\n-{OLD_LINE}\n+{NEW_LINE}\n"
    );
    for (name, content) in [
        (
            "Cargo.toml",
            "[package]\nname = \"dated\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", LIB),
        ("src/other.rs", other),
        ("src/date.rs", date.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(root.join(name), content)
            .map_err(|error| format!("write {name}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    drop(repo);
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    for finding in &findings {
        let owner = finding.probe.owner.as_ref().map(|owner| owner.0.as_str());
        if !owner.is_some_and(|owner| owner.ends_with("::is_valid")) {
            return Err(format!("premise: is_valid owns the finding: {finding:?}"));
        }
    }
    Ok(findings)
}

/// Reach is undecided and names `caller`; no test is related and nothing is
/// credited.
fn expect_undecided(name: &str, callers: &str, other: &str, caller: &str) -> Result<(), String> {
    let expected = format!("No test is seen calling {caller}, which calls is_valid;");
    for finding in findings(callers, other)? {
        if !finding.ripr.reach.summary.starts_with(&expected)
            || !finding.related_tests.is_empty()
            || matches!(
                finding.class,
                ExposureClass::NoStaticPath | ExposureClass::Exposed
            )
        {
            return Err(format!("{name}: wanted undecided reach, got {finding:?}"));
        }
    }
    Ok(())
}

fn expect_no_path(name: &str, callers: &str, other: &str) -> Result<(), String> {
    for finding in findings(callers, other)? {
        if finding.class != ExposureClass::NoStaticPath {
            return Err(format!("{name}: wanted no_static_path, got {finding:?}"));
        }
    }
    Ok(())
}

fn from_str(body: &str) -> String {
    format!(
        "impl std::str::FromStr for D {{\n    type Err = ();\n    fn from_str(s: &str) -> Result<D, ()> {{\n{body}\n        Ok(d)\n    }}\n}}\n\nfn read(s: &str) -> Result<D, ()> {{\n    if s == \"never\" {{\n        return Err(());\n    }}\n    Ok(D {{ day: s.len() as u8 }})\n}}\n"
    )
}

#[test]
fn a_helper_a_standard_trait_method_calls_on_a_local_value_is_undecided() -> Result<(), String> {
    for (name, body) in [
        (
            "a local struct literal",
            "        let d = D { day: s.len() as u8 };\n        if !d.is_valid() {\n            return Err(());\n        }",
        ),
        (
            "the type path",
            "        let d = D { day: s.len() as u8 };\n        if !D::is_valid(&d) {\n            return Err(());\n        }",
        ),
        (
            "the Self path",
            "        let d = D { day: s.len() as u8 };\n        if !Self::is_valid(&d) {\n            return Err(());\n        }",
        ),
        (
            "a local only the return type names",
            "        let d = read(s).or_else(|_| read(s))?;\n        if !d.is_valid() {\n            return Err(());\n        }",
        ),
    ] {
        expect_undecided(name, &from_str(body), "", "from_str")?;
    }
    Ok(())
}

/// A test calls the ordinary caller by name, so the chain climbs through it.
#[test]
fn a_helper_with_an_ordinary_caller_beside_the_trait_method_is_undecided() -> Result<(), String> {
    let parses = from_str(
        "        let d = D { day: s.len() as u8 };\n        if !d.is_valid() {\n            return Err(());\n        }",
    );
    let runs = "#[cfg(test)]\nmod tests {\n    use crate::D;\n    #[test]\n    fn runs() {\n        let d = \"ab\".parse::<D>().unwrap();\n        assert!(d.run());\n    }\n}\n";
    for (name, body) in [
        (
            "a built value",
            "let d = D { day: self.day };\n        d.is_valid()",
        ),
        ("self", "self.is_valid()"),
    ] {
        let run =
            format!("impl D {{\n    pub fn run(self) -> bool {{\n        {body}\n    }}\n}}\n");
        expect_undecided(name, &format!("{parses}\n{run}"), runs, "from_str")?;
    }
    Ok(())
}

#[test]
fn a_helper_two_standard_trait_methods_call_is_undecided() -> Result<(), String> {
    expect_undecided(
        "two callers",
        "impl std::ops::Neg for D {\n    type Output = bool;\n    fn neg(self) -> bool {\n        self.is_valid()\n    }\n}\n\nimpl std::ops::Not for D {\n    type Output = bool;\n    fn not(self) -> bool {\n        self.is_valid()\n    }\n}\n",
        "",
        "neg",
    )
}

#[test]
fn a_helper_no_standard_trait_method_is_shown_to_call_keeps_no_path() -> Result<(), String> {
    expect_no_path("nothing calls it", "", "")?;
    expect_no_path(
        "an inherent caller nothing names",
        "impl D {\n    pub fn lonely(n: u8) -> bool {\n        let d = D { day: n };\n        d.is_valid()\n    }\n}\n",
        "",
    )?;
    // The receiver is another crate's value: the call runs its `is_valid`.
    expect_no_path(
        "a receiver of an unknown type",
        "impl std::str::FromStr for D {\n    type Err = ();\n    fn from_str(s: &str) -> Result<D, ()> {\n        let checked = foreign::check(s);\n        if !checked.is_valid() {\n            return Err(());\n        }\n        Ok(D { day: 1 })\n    }\n}\n",
        "",
    )?;
    // The returned value is another local of the same name.
    expect_no_path(
        "a receiver shadowed before the return",
        &from_str(
            "        let d = foreign::check(s);\n        if !d.is_valid() {\n            return Err(());\n        }\n        let d = read(s)?;",
        ),
        "",
    )?;
    // A second production `is_valid` leaves the name without one callee.
    expect_no_path(
        "a name another type shares",
        &from_str(
            "        let d = D { day: s.len() as u8 };\n        if !d.is_valid() {\n            return Err(());\n        }",
        ),
        "pub struct Other;\n\nimpl Other {\n    fn is_valid(&self) -> bool {\n        true\n    }\n}\n",
    )
}

/// #11719: a trait method name two production impls share does not say which
/// one a test runs, so the class stays.
#[test]
fn a_trait_method_name_two_impls_share_keeps_no_path() -> Result<(), String> {
    expect_no_path(
        "two from_str impls",
        &from_str(
            "        let d = D { day: s.len() as u8 };\n        if !d.is_valid() {\n            return Err(());\n        }",
        ),
        "pub struct Other;\n\nimpl std::str::FromStr for Other {\n    type Err = ();\n    fn from_str(_: &str) -> Result<Other, ()> {\n        Ok(Other)\n    }\n}\n",
    )
}
