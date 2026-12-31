//! Two files each declare a type of one name with a method of one name
//! (#22947; RIPR-SPEC-0197). `door::State::step` changed. A test that calls
//! `lamp::State::step` passes whichever way the change goes, so it does not
//! credit the change, although the type name and the method name both match.
//! It does not count as a test of the changed type either (#22961). Nor does
//! a call by path, a root re-export or a glob import of that type (#23219), a call of its constructor (#23244)
//! or a direct call of its trait method (#23251).
//! The rows were checked with real `cargo test` runs on both versions.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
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
    let findings = findings_of(files, DIFF)?;
    let mut findings = findings
        .into_iter()
        .filter(|finding| finding.probe.family == ProbeFamily::MatchArm);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err("expected one match arm finding".to_string());
    };
    Ok(finding.class)
}

fn findings_of(files: &[(&str, &str)], diff: &str) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-same-type-name-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    for (relative, text) in [("Cargo.toml", manifest), ("diff.patch", diff)]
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
    Ok(output.findings)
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
        ("an unused type", mode.as_str()),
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

fn integration(import: &str, body: &str) -> String {
    format!("{import}\n\n#[test]\nfn steps() {{\n    {body}\n}}\n")
}

const BY_PATH: &str = "assert_eq!(State::step(State::Busy(1)), State::Busy(2));";

/// Each way to write a test of `State`, with the module it takes the type from
/// left open (#23219). The first text is `lib.rs`, the second the test.
fn ways_to_name(module: &str) -> Vec<(String, String)> {
    let root = format!("{LIBRARY}pub use {module}::State;\n");
    let direct = format!("use app::{module}::State;");
    let glob = format!("use app::{module}::*;");
    vec![
        (LIBRARY.to_string(), integration(&direct, BY_PATH)),
        (
            LIBRARY.to_string(),
            integration(
                &direct,
                "let s = State::Busy(1); let got = State::step(s); assert_eq!(got, State::Busy(2));",
            ),
        ),
        (
            LIBRARY.to_string(),
            integration(
                &direct,
                "assert_eq!(State::step(State::Idle).step(), State::Busy(2));",
            ),
        ),
        (root.clone(), integration("use app::State;", CALL)),
        (root.clone(), integration("use app::State;", BY_PATH)),
        (root.clone(), integration("use app::*;", CALL)),
        (
            format!("{LIBRARY}pub use crate::{module}::State;\n"),
            integration("use app::State;", CALL),
        ),
        (LIBRARY.to_string(), integration(&glob, CALL)),
        (LIBRARY.to_string(), integration(&glob, BY_PATH)),
        (
            LIBRARY.to_string(),
            format!("{glob}\n{}", unit(PARENT, CALL)),
        ),
    ]
}

fn class_of_way(library: &str, door: &str, test: &str) -> Result<ExposureClass, String> {
    class_of(&[
        ("src/lib.rs", library),
        ("src/door.rs", door),
        ("src/lamp.rs", STATE),
        ("tests/steps.rs", test),
    ])
}

#[test]
fn a_path_call_a_root_export_and_a_glob_of_the_other_type_are_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (library, test) in ways_to_name("lamp") {
        for door in [door(), STATE.to_string()] {
            if class_of_way(&library, &door, &test)? == ExposureClass::Exposed {
                wrong.push(format!("{library}{test}"));
            }
        }
    }
    let lamp = format!("{STATE}{}", unit(PARENT, BY_PATH));
    let class = class_of(&[
        ("src/lib.rs", LIBRARY),
        ("src/door.rs", &door()),
        ("src/lamp.rs", &lamp),
    ])?;
    if class == ExposureClass::Exposed {
        wrong.push("a path call in lamp.rs".to_string());
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    Ok(())
}

/// The same tests notice the change when they name the changed type.
#[test]
fn a_path_call_a_root_export_and_a_glob_of_the_changed_type_keep_the_credit() -> Result<(), String>
{
    let mut lost = Vec::new();
    let mut ways = ways_to_name("door");
    // The root's own item wins over its glob.
    ways.push((
        format!("{LIBRARY}pub use door::State;\npub use lamp::*;\n"),
        integration("use app::State;", CALL),
    ));
    // The path call of `lamp::State` stands beside one of the changed type.
    ways.push((
        LIBRARY.to_string(),
        integration(
            "use app::{door, lamp::State};",
            &format!(
                "assert_eq!(door::State::step(door::State::Busy(1)), door::State::Busy(2)); {BY_PATH}"
            ),
        ),
    ));
    for (library, test) in ways {
        let class = class_of_way(&library, STATE, &test)?;
        if class != ExposureClass::Exposed {
            lost.push(format!("{class:?}: {library}{test}"));
        }
    }
    assert!(lost.is_empty(), "not credited: {lost:#?}");
    Ok(())
}

/// A `let mut` keeps the type of its first value, so the whole test is read:
/// the assertion itself does not hold the call (#23219).
#[test]
fn a_mutable_value_of_the_other_type_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    let mut lost = Vec::new();
    let assigned =
        "let mut s = State::Busy(1);\n    s = s.step();\n    assert_eq!(s, State::Busy(2));";
    let looped = "let mut s = State::Busy(1);\n    for _ in 0..1 {\n        s = s.step();\n    }\n    assert_eq!(s, State::Busy(2));";
    let by_path =
        "let mut s = State::Busy(1);\n    s = State::step(s);\n    assert!(s == State::Busy(2));";
    for body in [assigned, looped, by_path] {
        let test = integration("use app::lamp::State;", body);
        if class_of_way(LIBRARY, STATE, &test)? == ExposureClass::Exposed {
            wrong.push(body);
        }
    }
    for body in [assigned, looped] {
        let test = integration("use app::door::State;", body);
        if class_of_way(LIBRARY, STATE, &test)? != ExposureClass::Exposed {
            lost.push(body);
        }
    }
    // The changed method's result reaches the other type's local.
    let mixed = integration(
        "use app::{door, lamp::State};",
        "let mut s = State::Busy(1); s = s.step();
    if let door::State::Busy(n) = door::State::Busy(1).step() { s = State::Busy(n); }
    assert_eq!(s, State::Busy(2));",
    );
    if class_of_way(LIBRARY, STATE, &mixed)? != ExposureClass::Exposed {
        lost.push("the changed result in the other type");
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    assert!(lost.is_empty(), "not credited: {lost:#?}");
    Ok(())
}

const BUILT: &str = "#[derive(Debug, Clone, PartialEq)]
pub struct State { pub base: i32, pub log: Vec<i32> }

impl State {
    pub fn new(n: i32) -> Self {
        Self {
            base: n + 1,
            log: Vec::new(),
        }
    }

    pub fn parse(text: &str) -> Option<State> {
        let n: i32 = text.parse().ok()?;
        Some(State {
            base: n * 2,
            log: Vec::new(),
        })
    }
}
";

/// Whether one integration test credits the change of `base` in
/// `door::State::new`, or in `door::State::parse` when the test calls that.
fn credits_built(library: &str, test: &str) -> Result<bool, String> {
    let (line, before, now) = if test.contains("::parse") {
        (15, "n * 3", "n * 2")
    } else {
        (7, "n + 2", "n + 1")
    };
    let diff = format!(
        "diff --git a/src/door.rs b/src/door.rs
--- a/src/door.rs
+++ b/src/door.rs
@@ -{line} +{line} @@
-            base: {before},
+            base: {now},
"
    );
    let findings = findings_of(
        &[
            ("src/lib.rs", library),
            ("src/door.rs", BUILT),
            ("src/lamp.rs", BUILT),
            ("tests/steps.rs", test),
        ],
        &diff,
    )?;
    if findings.is_empty() {
        return Err("expected a finding".to_string());
    }
    Ok(findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

/// A constructor has no receiver: the type in its path says which one runs
/// (#23244).
#[test]
fn a_constructor_of_the_other_files_type_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    let mut lost = Vec::new();
    for body in [
        "assert_eq!(State::new(1).base, 2);",
        "let s = State::new(1);\n    assert_eq!(s.base, 2);",
        "let mut s = State::new(1);\n    s.base += 1;\n    assert_eq!(s.base, 3);",
        "let s = State::parse(\"3\").unwrap();\n    assert_eq!(s.base, 6);",
    ] {
        for (module, notices) in [("lamp", false), ("door", true)] {
            let root = format!("{LIBRARY}pub use {module}::State;\n");
            for (library, test) in [
                (
                    LIBRARY,
                    integration(&format!("use app::{module}::State;"), body),
                ),
                (
                    LIBRARY,
                    integration(&format!("use app::{module}::*;"), body),
                ),
                (
                    LIBRARY,
                    integration(
                        &format!("use app::{module};"),
                        &body.replace("State", &format!("{module}::State")),
                    ),
                ),
                (
                    LIBRARY,
                    integration("", &body.replace("State", &format!("app::{module}::State"))),
                ),
                (root.as_str(), integration("use app::State;", body)),
            ] {
                let credited = credits_built(library, &test)?;
                match (credited, notices) {
                    (true, false) => wrong.push(test),
                    (false, true) => lost.push(test),
                    _ => {}
                }
            }
        }
    }
    assert!(wrong.is_empty(), "credited: {wrong:#?}");
    assert!(lost.is_empty(), "not credited: {lost:#?}");
    Ok(())
}

const PRICED: &str = "#[derive(Debug, Clone, PartialEq)]
pub struct State { pub base: i32 }

impl crate::Price for State {
    fn cost(&self, n: i32) -> i32 {
        self.base + n * 2
    }
}
";

/// Two types of one name each implement one trait (#23251).
#[test]
fn a_trait_method_of_the_other_files_type_is_not_credited() -> Result<(), String> {
    let library =
        format!("{LIBRARY}\npub trait Price {{\n    fn cost(&self, n: i32) -> i32;\n}}\n");
    let diff = "diff --git a/src/door.rs b/src/door.rs
--- a/src/door.rs
+++ b/src/door.rs
@@ -6 +6 @@
-        self.base + n * 3
+        self.base + n * 2
";
    let body = "assert_eq!(State { base: 1 }.cost(2), 5);";
    let handing_over = PRICED.replace(
        "self.base + n * 2",
        "crate::door::State { base: self.base }.cost(n)",
    );
    // The method is the changed one's, found through `Deref`.
    let deref = "#[derive(Debug, Clone, PartialEq)]
pub struct State { pub base: i32 }

impl std::ops::Deref for State {
    type Target = crate::door::State;
    fn deref(&self) -> &crate::door::State {
        Box::leak(Box::new(crate::door::State { base: self.base }))
    }
}
";
    for (name, lamp, module, credited) in [
        ("the other type", PRICED, "lamp", false),
        ("the changed type", PRICED, "door", true),
        (
            "a method that hands over",
            handing_over.as_str(),
            "lamp",
            true,
        ),
        ("a type that derefs to the changed one", deref, "lamp", true),
    ] {
        let test = integration(&format!("use app::{{Price, {module}::State}};"), body);
        let findings = findings_of(
            &[
                ("src/lib.rs", library.as_str()),
                ("src/door.rs", PRICED),
                ("src/lamp.rs", lamp),
                ("tests/steps.rs", test.as_str()),
            ],
            diff,
        )?;
        assert!(!findings.is_empty(), "{name}: no finding");
        assert_eq!(
            findings
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            credited,
            "{name}"
        );
    }
    Ok(())
}
