//! A method receiver bound by a tuple pattern (#17397; RIPR-SPEC-0197).
//! `let (s, _r) = bounded::<i32>(3); assert_eq!(s.room(), 3);` types `s` from
//! the declared tuple return type of `bounded`, the way
//! `let s: Sender<i32> = ..` types it from its annotation. A receiver at
//! another position, a rest pattern and a same-named local function keep
//! their readings.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-tuple-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// The changed library: `room` gains `+ 1` (the diff below). With
/// `receiver_room`, `Receiver` also declares a `room`, so a call on the
/// tuple's second element is a call on another owner.
fn library(receiver_room: bool) -> String {
    let receiver_room = if receiver_room {
        "    pub fn room(&self) -> usize {\n        self.cap\n    }\n"
    } else {
        ""
    };
    format!(
        "pub struct Sender<T> {{\n    cap: usize,\n    items: Vec<T>,\n}}\n\
         pub struct Receiver<T> {{\n    cap: usize,\n    items: Vec<T>,\n}}\n\
         pub fn bounded<T>(cap: usize) -> (Sender<T>, Receiver<T>) {{\n    \
         (Sender {{ cap, items: Vec::new() }}, Receiver {{ cap, items: Vec::new() }})\n}}\n\
         impl<T> Sender<T> {{\n    pub fn room(&self) -> usize {{\n        \
         self.cap - self.items.len() + 1\n    }}\n}}\n\
         impl<T> Receiver<T> {{\n    pub fn capacity(&self) -> usize {{\n        \
         self.cap + self.items.len()\n    }}\n{receiver_room}}}\n"
    )
}

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -13,3 +13,3 @@ impl<T> Sender<T> {\n     pub fn room(&self) -> usize {\n-        self.cap - self.items.len()\n+        self.cap - self.items.len() + 1\n     }\n";

/// The return-value finding for the `room` change, with the integration test
/// body `lines` inside `fn room_starts_full`.
fn room_finding(receiver_room: bool, lines: &[&str]) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let write = |path: &str, text: &str| -> Result<(), String> {
        let target = scratch.0.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())
    };
    write("Cargo.toml", MANIFEST)?;
    let source = library(receiver_room);
    if !source.contains("self.cap - self.items.len() + 1") {
        return Err("the library does not spell the changed line".to_string());
    }
    write("src/lib.rs", &source)?;
    let mut test = String::from("use chan::*;\n\n#[test]\nfn room_starts_full() {\n");
    for line in lines {
        test.push_str("    ");
        test.push_str(line);
        test.push('\n');
    }
    test.push_str("}\n");
    write("tests/probe.rs", &test)?;
    write("change.diff", DIFF)?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .cloned()
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

fn class_of(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or_default()
}

/// The relation reason of the related test row for `room_starts_full`.
fn relation_of(finding: &Value) -> Result<String, String> {
    finding["related_tests"]
        .as_array()
        .ok_or("missing related_tests")?
        .iter()
        .find(|row| row["name"] == "room_starts_full")
        .and_then(|row| row["relation_reason"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no row for room_starts_full: {finding}"))
}

#[test]
fn a_typed_let_receiver_is_credited_as_the_control() -> Result<(), String> {
    let finding = room_finding(
        false,
        &[
            "let s: Sender<i32> = bounded::<i32>(3).0;",
            "assert_eq!(s.room(), 3);",
        ],
    )?;
    assert_eq!(class_of(&finding), "exposed", "{finding}");
    assert_eq!(relation_of(&finding)?, "direct_owner_call");
    Ok(())
}

#[test]
fn a_tuple_pattern_receiver_is_typed_by_the_factory_return() -> Result<(), String> {
    for binding in [
        "let (s, _r) = bounded::<i32>(3);",
        "let (mut s, _) = bounded::<i32>(3);",
        "let (s, _r): (Sender<i32>, Receiver<i32>) = bounded(3);",
    ] {
        let finding = room_finding(false, &[binding, "assert_eq!(s.room(), 3);"])?;
        assert_eq!(class_of(&finding), "exposed", "{binding}: {finding}");
        assert_eq!(relation_of(&finding)?, "direct_owner_call", "{binding}");
    }
    Ok(())
}

#[test]
fn a_same_named_method_on_the_other_tuple_element_is_not_the_owner() -> Result<(), String> {
    for binding in [
        "let (_s, r) = bounded::<i32>(3);",
        "let (_s, r): (Sender<i32>, Receiver<i32>) = bounded(3);",
    ] {
        let finding = room_finding(true, &[binding, "assert_eq!(r.room(), 3);"])?;
        assert_ne!(
            relation_of(&finding)?,
            "direct_owner_call",
            "{binding}: {finding}"
        );
        assert_ne!(class_of(&finding), "exposed", "{binding}: {finding}");
    }
    Ok(())
}

#[test]
fn unread_tuple_shapes_type_nothing() -> Result<(), String> {
    for lines in [
        // A rest element leaves the arity to inference.
        &[
            "let (s, ..) = bounded::<i32>(3);",
            "assert_eq!(s.room(), 3);",
        ][..],
        // A nested tuple is not a flat pattern.
        &[
            "let ((s, _r), _x) = (bounded::<i32>(3), 1);",
            "assert_eq!(s.room(), 3);",
        ][..],
        // A local `fn bounded` is not the workspace declaration.
        &[
            "fn bounded<T>(c: usize) -> (Sender<T>, Receiver<T>) { chan::bounded(c + 1) }",
            "let (s, _r) = bounded::<i32>(3);",
            "assert_eq!(s.room(), 3);",
        ][..],
        // A later `let` rebinds the receiver.
        &[
            "let (s, _r) = bounded::<i32>(3);",
            "let s = chan::bounded::<i32>(9).0;",
            "assert_eq!(s.room(), 3);",
        ][..],
    ] {
        let finding = room_finding(false, lines)?;
        assert_ne!(
            relation_of(&finding)?,
            "direct_owner_call",
            "{lines:?}: {finding}"
        );
        assert_ne!(class_of(&finding), "exposed", "{lines:?}: {finding}");
    }
    Ok(())
}
