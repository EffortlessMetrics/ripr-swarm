//! Two files each declare a type of one name with a method of one name
//! (#22947; RIPR-SPEC-0197). `door::State::step` changed. A test that calls
//! `lamp::State::step` passes whichever way the change goes, so it does not
//! credit the change, although the type name and the method name both match.
//! It does not count as a test of the changed type either (#22961).
//! The rows were checked with real `cargo test` runs on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const STATE: &str = "#[derive(Debug, Clone, PartialEq)]
pub enum State { Idle, Busy(i32), Done }

impl State {
    pub fn new(n: i32) -> Self { State::Busy(n) }

    pub fn step(self) -> State {
        match self {
            State::Idle => State::Busy(1),
            State::Busy(n) if n > 2 => State::Done,
            State::Busy(n) => State::Busy(n + 1),
            State::Done => State::Done,
        }
    }
}
";

const LIBRARY: &str = "pub mod door;\npub mod lamp;\n";

const DIFF: &str = "diff --git a/src/door.rs b/src/door.rs
--- a/src/door.rs
+++ b/src/door.rs
@@ -11 +11 @@
-            State::Busy(n) => State::Busy(n - 1),
+            State::Busy(n) => State::Busy(n + 1),
";

/// A `tests` module with one import line and one test body.
fn unit(import: &str, body: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    {import}\n\n    #[test]\n    fn steps() {{\n        {body}\n    }}\n}}\n"
    )
}

/// `door.rs` with a test that never enters the changed arm.
fn door() -> String {
    door_asserting("assert_eq!(State::Done.step(), State::Done);")
}

fn door_asserting(body: &str) -> String {
    format!("{STATE}{}", unit("use super::*;", body))
}

/// The class of the changed arm for these files.
fn class_of(files: &[(&str, &str)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-same-type-name-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    for (relative, text) in [("Cargo.toml", manifest), ("diff.patch", DIFF)]
        .iter()
        .chain(files)
    {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == ProbeFamily::MatchArm);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err("expected one match arm finding".to_string());
    };
    Ok(finding.class)
}

const PARENT: &str = "use super::*;";
const CALL: &str = "assert_eq!(State::Busy(1).step(), State::Busy(2));";

#[test]
fn a_test_of_the_other_files_type_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (import, body) in [
        (PARENT, CALL),
        ("use super::State;", CALL),
        (
            PARENT,
            "assert_eq!(State::Idle.step().step(), State::Busy(2));",
        ),
        (PARENT, "assert_eq!(State::new(1).step(), State::Busy(2));"),
        (
            PARENT,
            "let s = State::Busy(1); assert_eq!(s.step(), State::Busy(2));",
        ),
        (
            PARENT,
            "let got = State::Busy(1).step(); assert_eq!(got, State::Busy(2));",
        ),
        (
            PARENT,
            "let s = State::new(1); let got = s.step(); assert_eq!(got, State::Busy(2));",
        ),
    ] {
        let lamp = format!("{STATE}{}", unit(import, body));
        // With a test of its own, and with none.
        for door in [door(), STATE.to_string()] {
            let class = class_of(&[
                ("src/lib.rs", LIBRARY),
                ("src/door.rs", &door),
                ("src/lamp.rs", &lamp),
            ])?;
            if class == ExposureClass::Exposed {
                wrong.push(format!("{import} {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    Ok(())
}

#[test]
fn an_import_of_the_other_files_type_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    let door = door();
    for import in ["use app::lamp::State;", "use app::{door, lamp::{State}};"] {
        let test = format!("{import}\n\n#[test]\nfn steps() {{ {CALL} }}\n");
        let class = class_of(&[
            ("src/lib.rs", LIBRARY),
            ("src/door.rs", &door),
            ("src/lamp.rs", STATE),
            ("tests/steps.rs", &test),
        ])?;
        if class == ExposureClass::Exposed {
            wrong.push(import.to_string());
        }
    }
    let library = format!("{LIBRARY}{}", unit("use crate::lamp::State;", CALL));
    let class = class_of(&[
        ("src/lib.rs", &library),
        ("src/door.rs", &door),
        ("src/lamp.rs", STATE),
    ])?;
    if class == ExposureClass::Exposed {
        wrong.push("use crate::lamp::State;".to_string());
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    Ok(())
}

/// The test in `door.rs` alone never enters the changed arm. A test of the
/// other `State` beside it changes nothing about that (#22961), whichever arm
/// of its own type it enters.
#[test]
fn a_test_of_the_other_type_does_not_hide_an_arm_never_entered() -> Result<(), String> {
    let mut wrong = Vec::new();
    let door = door_asserting("assert_eq!(State::Idle.step(), State::Busy(1));");
    for body in [
        CALL,
        "assert_eq!(State::Busy(2).step(), State::Busy(3));",
        "assert_eq!(State::Idle.step(), State::Busy(1));",
        "assert_eq!(State::Done.step(), State::Done);",
        "assert_eq!(State::Idle.step().step().step(), State::Busy(3));",
        "let s = State::new(2); let got = s.step(); assert_eq!(got, State::Busy(3));",
    ] {
        let lamp = format!("{STATE}{}", unit(PARENT, body));
        let class = class_of(&[
            ("src/lib.rs", LIBRARY),
            ("src/door.rs", &door),
            ("src/lamp.rs", &lamp),
        ])?;
        if class == ExposureClass::Exposed {
            wrong.push(body);
        }
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    Ok(())
}

/// The method name alone is shared here: any other type with a `step`, or a
/// free `step`, once hid that the test never enters the changed arm (#22961).
#[test]
fn another_type_with_the_method_does_not_hide_an_arm_never_entered() -> Result<(), String> {
    let mode = STATE.replace("State", "Mode");
    let tested = format!(
        "{mode}{}",
        unit(PARENT, "assert_eq!(Mode::Busy(2).step(), Mode::Busy(3));")
    );
    let free = "pub fn step(n: i32) -> i32 {\n    n + 1\n}\n";
    let idle = door_asserting("assert_eq!(State::Idle.step(), State::Busy(1));");
    let entering = door_asserting(CALL);
    for (name, lamp) in [
        ("an untested type", mode.as_str()),
        ("a tested type", tested.as_str()),
        ("a free function", free),
    ] {
        for (door, credited) in [(&idle, false), (&entering, true)] {
            let class = class_of(&[
                ("src/lib.rs", LIBRARY),
                ("src/door.rs", door),
                ("src/lamp.rs", lamp),
            ])?;
            assert_eq!(
                class == ExposureClass::Exposed,
                credited,
                "{name}, credited: {credited}, read {class:?}"
            );
        }
    }
    Ok(())
}

/// Each of these tests fails when the changed line is wrong.
#[test]
fn a_test_that_runs_the_changed_type_keeps_its_credit() -> Result<(), String> {
    let own = format!("{STATE}{}", unit(PARENT, CALL));
    let other_arm = door_asserting("assert_eq!(State::Idle.step(), State::Busy(1));");
    let imported = format!("{STATE}{}", unit("use crate::door::State;", CALL));
    // `lamp::State` hands its step to the changed one.
    let handing_over = format!(
        "#[derive(Debug, Clone, PartialEq)]
pub enum State {{ Idle, Busy(i32), Done }}

impl State {{
    pub fn step(self) -> crate::door::State {{
        let State::Busy(n) = self else {{ return crate::door::State::Idle }};
        crate::door::State::Busy(n).step()
    }}
}}
{}",
        unit(
            PARENT,
            "assert_eq!(State::Busy(1).step(), crate::door::State::Busy(2));"
        )
    );
    let reexported = format!("{LIBRARY}pub use door::State;\n");
    let external =
        |import: &str, body: &str| format!("{import}\n\n#[test]\nfn steps() {{ {body} }}\n");
    let through_module = external("use app::door::State;", CALL);
    let through_root = external("use app::State;", CALL);
    let both = external(
        "use app::{door, lamp::State};",
        &format!("assert_eq!(door::State::Busy(1).step(), door::State::Busy(2)); {CALL}"),
    );
    for (name, library, door, lamp, test) in [
        ("its own test", LIBRARY, own.as_str(), own.as_str(), ""),
        (
            "its own test beside another arm of the other type",
            LIBRARY,
            own.as_str(),
            other_arm.as_str(),
            "",
        ),
        (
            "an import in lamp.rs",
            LIBRARY,
            STATE,
            imported.as_str(),
            "",
        ),
        (
            "a method that hands over",
            LIBRARY,
            STATE,
            handing_over.as_str(),
            "",
        ),
        (
            "an integration test",
            LIBRARY,
            STATE,
            STATE,
            through_module.as_str(),
        ),
        (
            "a root re-export",
            reexported.as_str(),
            STATE,
            STATE,
            through_root.as_str(),
        ),
        (
            "both types in one test",
            LIBRARY,
            STATE,
            STATE,
            both.as_str(),
        ),
    ] {
        assert_eq!(
            class_of(&[
                ("src/lib.rs", library),
                ("src/door.rs", door),
                ("src/lamp.rs", lamp),
                ("tests/steps.rs", test),
            ])?,
            ExposureClass::Exposed,
            "{name}"
        );
    }
    Ok(())
}
