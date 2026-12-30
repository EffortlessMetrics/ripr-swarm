//! Public-API controls for `assert!(owner(..))` whose input is unwrapped in
//! the condition (#20447): the `.unwrap()` builds the value and does not make
//! the assertion a smoke check, unless it reads the owner's own result.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIBRARY: &str = "pub struct Tag {
    pub n: i64,
}
impl Tag {
    pub fn parse(text: &str) -> Result<Tag, String> {
        Ok(Tag { n: text.len() as i64 - 1 })
    }
    pub fn is_blank(&self) -> bool {
        METHOD
    }
    pub fn blank_side(&self) -> Option<bool> {
        OPTION
    }
}
pub fn blank(n: i64) -> bool {
    FREE
}
pub fn reaches(n: i64, _tag: Tag) -> bool {
    BOUND
}
pub fn always(_seen: bool) -> bool {
    true
}
";

/// The placeholder of each owner's body, with its new and its old text.
const METHOD: [&str; 3] = ["METHOD", "self.n.is_negative()", "self.n.is_positive()"];
const OPTION: [&str; 3] = ["OPTION", "Some(self.n > 0)", "Some(self.n < 0)"];
const BOUND: [&str; 3] = ["BOUND", "n > 10", "n >= 10"];
const FREE: [&str; 3] = ["FREE", "n.is_negative()", "n.is_positive()"];

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the change of `owner`'s body, and the kind and strength read
/// from the crate's one test, whose body is `body`.
fn reading(owner: [&str; 3], body: &str) -> Result<(ExposureClass, String), String> {
    family_reading(ProbeFamily::ReturnValue, owner, body)
}

/// [`reading`] of the finding of `family`.
fn family_reading(
    family: ProbeFamily,
    owner: [&str; 3],
    body: &str,
) -> Result<(ExposureClass, String), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-bool-parsed-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let [changed, new, old] = owner;
    let line = LIBRARY
        .lines()
        .position(|line| line.trim() == changed)
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in the library")?;
    let library = [METHOD, OPTION, FREE, BOUND]
        .iter()
        .fold(LIBRARY.to_string(), |text, [slot, current, _]| {
            text.replace(slot, current)
        });
    let indent = if matches!(changed, "FREE" | "BOUND") {
        "    "
    } else {
        "        "
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.0.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"tags\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", library),
        (
            "tests/api.rs",
            format!("use tags::*;\n\n#[test]\nfn reads_the_answer() {{\n    {body}\n}}\n"),
        ),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{indent}{old}
+{indent}{new}
"
            ),
        ),
    ] {
        std::fs::write(repo.0.join(relative), text)
            .map_err(|error| format!("write {relative} failed: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == family)
        .ok_or("premise: the changed body has a finding of that family")?;
    let test = finding
        .related_tests
        .iter()
        .find(|test| test.name == "reads_the_answer")
        .ok_or("premise: the test is related to the changed function")?;
    Ok((
        finding.class.clone(),
        format!("{:?} {:?}", test.oracle_kind, test.oracle_strength),
    ))
}

#[test]
fn an_unwrap_that_builds_the_input_keeps_the_bool_pin() -> Result<(), String> {
    for (owner, body) in [
        (METHOD, "assert!(Tag::parse(\"\").unwrap().is_blank());"),
        (METHOD, "assert!(!Tag::parse(\"ab\").unwrap().is_blank());"),
        (
            METHOD,
            "assert!(tags::Tag::parse(\"\").expect(\"a tag\").is_blank());",
        ),
        (
            METHOD,
            "assert!(Tag::parse(\"\").unwrap().is_blank(), \"empty text\");",
        ),
        (FREE, "assert!(blank(\"-1\".parse().unwrap()));"),
        (
            FREE,
            "assert!(!blank(\"1\".parse::<i64>().expect(\"digits\")));",
        ),
    ] {
        let (class, oracle) = reading(owner, body)?;
        if class != ExposureClass::Exposed || oracle != "RelationalCheck Strong" {
            return Err(format!("`{body}`: got {class:?}, {oracle}"));
        }
    }
    Ok(())
}

#[test]
fn an_unwrap_outside_the_owners_input_stays_a_weak_check() -> Result<(), String> {
    let control = "assert_eq!(Tag::parse(\"ab\").unwrap().blank_side().unwrap(), true);";
    let (class, _) = reading(OPTION, control)?;
    if class != ExposureClass::Exposed {
        return Err(format!(
            "premise: the option is pinned by `assert_eq!`, got {class:?}"
        ));
    }
    for (owner, body) in [
        // The unwrap reads the owner's own result: a check of the option,
        // which only the `assert_eq!` form is read for today.
        (
            OPTION,
            "assert!(Tag::parse(\"ab\").unwrap().blank_side().unwrap());",
        ),
        // The owner's answer goes into another call, which returns true.
        (
            METHOD,
            "assert!(always(Tag::parse(\"\").unwrap().is_blank()));",
        ),
        (FREE, "assert!(always(blank(\"-1\".parse().unwrap())));"),
        // The other operand decides.
        (
            METHOD,
            "assert!(Tag::parse(\"\").unwrap().is_blank() || true);",
        ),
        (
            METHOD,
            "assert!(!(Tag::parse(\"ab\").unwrap().is_blank() && false));",
        ),
        // The closure is never called.
        (
            METHOD,
            "assert!(Vec::<Tag>::new().iter().all(|_| Tag::parse(\"\").unwrap().is_blank()));",
        ),
        // Only a message holds the call.
        (
            METHOD,
            "assert!(Some(1).is_some(), \"{}\", Tag::parse(\"\").unwrap().is_blank());",
        ),
    ] {
        let (class, oracle) = reading(owner, body)?;
        if class == ExposureClass::Exposed || oracle != "SmokeOnly Smoke" {
            return Err(format!("`{body}`: got {class:?}, {oracle}"));
        }
    }
    Ok(())
}

/// A changed boundary has a `predicate` finding beside its `return_value`
/// one; both read the assertion on the boundary's own call.
#[test]
fn an_unwrap_beside_the_boundary_input_pairs_with_the_boundary() -> Result<(), String> {
    for (input, expected) in [
        ("10", ExposureClass::Exposed),
        // The old and the new operator agree here.
        ("11", ExposureClass::WeaklyExposed),
    ] {
        let not = if input == "10" { "!" } else { "" };
        let call = format!("reaches({input}, Tag::parse(\"\").unwrap())");
        for body in [
            format!("assert!({not}{call});"),
            format!("assert_eq!({call}, {});", input == "11"),
        ] {
            let (class, _) = family_reading(ProbeFamily::Predicate, BOUND, &body)?;
            if class != expected {
                return Err(format!("`{body}`: expected {expected:?}, got {class:?}"));
            }
        }
    }
    Ok(())
}
