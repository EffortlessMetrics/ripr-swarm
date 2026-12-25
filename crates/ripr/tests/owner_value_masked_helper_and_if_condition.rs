//! Public-API controls for two masked owner-value shapes (#17066).
//!
//! 1. A one-argument helper that never reads its argument
//!    (`fn ignore(v: bool) -> bool { let _ = v; true }`) answers the same for
//!    either version of the owner, so `assert_eq!(ignore(over(10)), true)`
//!    must not read `exposed` (diff scope) or `strongly_gripped` (repo
//!    scope). Helpers that read their argument keep today's forwarding
//!    reading.
//! 2. A predicate that is the condition of a `bool` owner's whole `if` tail
//!    is observable only through the returned value, so a repo-scope masked
//!    assertion must not strongly grip it. Owners with another channel (a
//!    `&mut self`) or an effectful branch keep their existing reading.
//!
//! Each case writes a small crate, changes `qty > 10` to `qty >= 10` on line
//! 2, and calls `over(10)`, the input the two versions disagree on. Static
//! evidence only: no case claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-owner-value-17066-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The owner's whole tail is the comparison.
const TAIL: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}\n",
    "-    qty > 10\n+    qty >= 10\n",
);

/// The comparison is the condition of the owner's whole `if` tail.
const IF_TAIL: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    if qty >= 10 { true } else { false }\n}\n",
    "-    if qty > 10 { true } else { false }\n+    if qty >= 10 { true } else { false }\n",
);

/// An `else if` chain whose first condition changed.
const ELSE_IF_TAIL: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    if qty >= 10 { true } else if qty < 3 { false } else { false }\n}\n",
    "-    if qty > 10 { true } else if qty < 3 { false } else { false }\n+    if qty >= 10 { true } else if qty < 3 { false } else { false }\n",
);

/// A branch value computed from a parameter, still free of calls.
const IF_COMPUTED_BRANCH: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    if qty >= 10 { qty % 2 == 0 } else { false }\n}\n",
    "-    if qty > 10 { qty % 2 == 0 } else { false }\n+    if qty >= 10 { qty % 2 == 0 } else { false }\n",
);

/// #17711: a branch comparing against a `const` of a primitive type.
const IF_CONST_BRANCH: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    if qty >= 10 { qty == LIMIT } else { false }\n}\npub const LIMIT: u32 = 12;\n",
    "-    if qty > 10 { qty == LIMIT } else { false }\n+    if qty >= 10 { qty == LIMIT } else { false }\n",
);

/// A branch that calls a function: the branch may have an effect the
/// returned value does not carry.
const IF_CALLING_BRANCH: (&str, &str) = (
    "pub fn over(qty: u32) -> bool {\n    if qty >= 10 { note(qty) } else { false }\n}\npub fn note(qty: u32) -> bool {\n    qty > 0\n}\n",
    "-    if qty > 10 { note(qty) } else { false }\n+    if qty >= 10 { note(qty) } else { false }\n",
);

/// #17066 review: branches whose value can panic when the mutant selects
/// them. A masked assertion still goes red on such a mutant, so these keep
/// their strong grip. Each pairs the owner with its changed condition.
const PANICKING_BRANCHES: [(&str, &str); 17] = [
    (
        "pub fn over(i: usize) -> bool {\n    if i < 10 { T[i] } else { false }\n}\nconst T: [bool; 10] = [true; 10];\n",
        "i < 10",
    ),
    (
        "pub fn over(qty: usize) -> bool {\n    if qty > 10 { [true][qty] } else { false }\n}\n",
        "qty > 10",
    ),
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { 100 / (qty - 10) > 1 } else { false }\n}\n",
        "qty > 10",
    ),
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty - 11 > 0 } else { false }\n}\n",
        "qty > 10",
    ),
    // #17276: an operator on a user type can be overloaded to panic.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { PROBE == PROBE } else { false }\n}\npub struct Loud;\npub const PROBE: Loud = Loud;\nimpl PartialEq for Loud {\n    fn eq(&self, _: &Self) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { !PROBE } else { false }\n}\npub struct Loud;\npub const PROBE: Loud = Loud;\nimpl std::ops::Not for Loud {\n    type Output = bool;\n    fn not(self) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { PROBE % 2 } else { false }\n}\npub struct Loud;\npub const PROBE: Loud = Loud;\nimpl std::ops::Rem<u32> for Loud {\n    type Output = bool;\n    fn rem(self, _: u32) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    // #17711 review: the owner's `LIMIT` comes from an expansion the syntax
    // does not show, and the file's only `u32` `LIMIT` is out of its scope:
    // a macro expands the owner's `LIMIT: Loud`; the `u32` one sits in a nested module.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty == LIMIT } else { false }\n}\npub struct Loud;\nimpl PartialEq<Loud> for u32 {\n    fn eq(&self, _: &Loud) -> bool {\n        panic!(\"loud\")\n    }\n}\nmacro_rules! k {\n    () => {\n        pub const LIMIT: Loud = Loud;\n    };\n}\nk!();\npub mod m {\n    pub const LIMIT: u32 = 12;\n}\n",
        "qty > 10",
    ),
    // an associated const.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty == LIMIT } else { false }\n}\npub struct Loud;\nimpl PartialEq<Loud> for u32 {\n    fn eq(&self, _: &Loud) -> bool {\n        panic!(\"loud\")\n    }\n}\nmacro_rules! k {\n    () => {\n        pub const LIMIT: Loud = Loud;\n    };\n}\nk!();\npub struct Other;\nimpl Other {\n    pub const LIMIT: u32 = 1;\n}\n",
        "qty > 10",
    ),
    // `include!` brings `LIMIT: Loud`.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty == LIMIT } else { false }\n}\npub struct Loud;\nimpl PartialEq<Loud> for u32 {\n    fn eq(&self, _: &Loud) -> bool {\n        panic!(\"loud\")\n    }\n}\ninclude!(\"k.in\");\npub mod m {\n    pub const LIMIT: u32 = 12;\n}\n",
        "qty > 10",
    ),
    // a function-local const.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty == LIMIT } else { false }\n}\npub struct Loud;\nimpl PartialEq<Loud> for u32 {\n    fn eq(&self, _: &Loud) -> bool {\n        panic!(\"loud\")\n    }\n}\nmacro_rules! k {\n    () => {\n        pub const LIMIT: Loud = Loud;\n    };\n}\nk!();\npub fn other() -> u32 {\n    const LIMIT: u32 = 3;\n    LIMIT\n}\n",
        "qty > 10",
    ),
    // #17711: a const read as primitive only when its declared type is.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { qty == LIMIT } else { false }\n}\npub struct Loud;\npub const LIMIT: Loud = Loud;\nimpl PartialEq<Loud> for u32 {\n    fn eq(&self, _: &Loud) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    // #17711 review: a `let` condition binds `LIMIT` to a user value, and the
    // branch divides that binding; the file's `u32` `LIMIT` must not lend its
    // type to the name.
    (
        "pub fn over(qty: u32) -> bool {\n    if let Some(LIMIT) = WRAP { LIMIT / 2 > 1 } else { false }\n}\npub const LIMIT: u32 = 12;\npub struct Loud;\npub const WRAP: Option<Loud> = Some(Loud);\nimpl std::ops::Div<u32> for Loud {\n    type Output = u32;\n    fn div(self, _: u32) -> u32 {\n        panic!(\"loud\")\n    }\n}\n",
        "let Some(LIMIT) = WRAP",
    ),
    // a nested block's `let` shadows the file's `u32` `LIMIT`.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { { let LIMIT = Loud; LIMIT == 1 } } else { false }\n}\npub const LIMIT: u32 = 12;\npub struct Loud;\nimpl PartialEq<u32> for Loud {\n    fn eq(&self, _: &u32) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    // #17757 review: a nested block's `const` or `static` item shadows the
    // file's `u32` `LIMIT` like a `let` does.
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { { const LIMIT: Loud = Loud; LIMIT == 1 } } else { false }\n}\npub const LIMIT: u32 = 12;\npub struct Loud;\nimpl PartialEq<u32> for Loud {\n    fn eq(&self, _: &u32) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { { static LIMIT: Loud = Loud; LIMIT == 1 } } else { false }\n}\npub const LIMIT: u32 = 12;\npub struct Loud;\nimpl PartialEq<u32> for Loud {\n    fn eq(&self, _: &u32) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
    // a nested block's `const` shadows the `u32` parameter (read weak since #17276).
    (
        "pub fn over(qty: u32) -> bool {\n    if qty > 10 { { const qty: Loud = Loud; qty == 1 } } else { false }\n}\npub struct Loud;\nimpl PartialEq<u32> for Loud {\n    fn eq(&self, _: &u32) -> bool {\n        panic!(\"loud\")\n    }\n}\n",
        "qty > 10",
    ),
];

/// Test-module helpers. `ignore`, `wild`, `unread` and `dropped` never read
/// their argument; the rest do, or cannot be resolved to one item.
const HELPERS: &str = "    fn ignore(v: bool) -> bool {
        let _ = v;
        true
    }
    fn wild(_: bool) -> bool {
        true
    }
    fn unread<T>(_v: T) -> bool {
        true
    }
    fn dropped(v: bool) -> bool {
        v;
        true
    }
    fn first(a: bool, _b: bool) -> bool {
        a
    }
    fn keep(v: bool) -> bool {
        v
    }
    fn negate(v: bool) -> bool {
        !v
    }
    fn render(v: bool) -> String {
        format!(\"{v}\")
    }
    fn discard_then_keep(v: bool) -> bool {
        let _ = v;
        v
    }
    mod other {
        pub fn twice(v: bool) -> bool {
            v
        }
    }
    fn twice(_v: bool) -> bool {
        true
    }
";

/// #17276: `pass` reaches the test through a glob from another file, while
/// this file declares only an unused ignoring decoy of that name.
const GLOB_FORWARDING: Layout = Layout {
    lib_tail: "pub mod forwarding;\n",
    helpers: "    use crate::forwarding::*;\n    mod decoy {\n        pub fn pass(_: bool) -> bool {\n            true\n        }\n    }\n",
    files: &[(
        "src/forwarding.rs",
        "pub fn pass(v: bool) -> bool {\n    v\n}\n",
    )],
};

/// The same decoy with no glob import: `pass` names the file's only helper.
const LOCAL_ONLY: Layout = Layout {
    lib_tail: "",
    helpers: "    fn pass(_: bool) -> bool {\n        true\n    }\n",
    files: &[],
};

/// The default test module: [`HELPERS`] beside `use super::*;`.
const DEFAULT_LAYOUT: Layout = Layout {
    lib_tail: "",
    helpers: HELPERS,
    files: &[],
};

struct Layout {
    /// Items after the owner in `src/lib.rs`.
    lib_tail: &'static str,
    /// The test module's items besides `use super::*;` and the test.
    helpers: &'static str,
    /// Other files of the crate, by path.
    files: &'static [(&'static str, &'static str)],
}

fn subject(owner: (&str, &str), body: &str) -> Result<Scratch, String> {
    subject_in(owner, &DEFAULT_LAYOUT, body)
}

fn subject_in(owner: (&str, &str), layout: &Layout, body: &str) -> Result<Scratch, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "{}{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{}\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n",
        owner.0, layout.lib_tail, layout.helpers
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    for (path, text) in layout.files {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n{}",
        owner.1
    );
    std::fs::write(scratch.0.join("change.diff"), diff).map_err(|error| error.to_string())?;
    Ok(scratch)
}

/// The diff-scope predicate finding's (classification, discriminate summary).
fn predicate_finding(owner: (&str, &str), body: &str) -> Result<(String, String), String> {
    predicate_finding_in(owner, &DEFAULT_LAYOUT, body)
}

fn predicate_finding_in(
    owner: (&str, &str),
    layout: &Layout,
    body: &str,
) -> Result<(String, String), String> {
    let scratch = subject_in(owner, layout, body)?;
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
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .ok_or_else(|| format!("no predicate finding: {json}"))?;
    Ok((
        finding["classification"]
            .as_str()
            .ok_or("missing classification")?
            .to_string(),
        finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .ok_or("missing discriminate summary")?
            .to_string(),
    ))
}

/// The repo-scope (grip class, related-test oracle strength) of every seam on
/// `over`, keyed by seam kind and changed expression.
fn repo_grips(owner: (&str, &str), body: &str) -> Result<Vec<(String, String, String)>, String> {
    let scratch = subject(owner, body)?;
    let output = ripr::app::repo_seam_inventory_input(CheckInput {
        root: scratch.0.clone(),
        mode: Mode::Fast,
        ..CheckInput::default()
    });
    let rendered = render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(report["run_status"], "complete", "{body}: {report}");
    let mut grips = Vec::new();
    for seam in report["seams"].as_array().ok_or("missing repo seams")? {
        if seam["owner"] != "src/lib.rs::over" {
            continue;
        }
        let related = seam["related_tests"]
            .as_array()
            .ok_or("missing related tests")?;
        assert_eq!(related.len(), 1, "{body}: {seam}");
        grips.push((
            format!(
                "{} {}",
                seam["kind"].as_str().unwrap_or_default(),
                seam["expression"].as_str().unwrap_or_default()
            ),
            seam["grip_class"].as_str().unwrap_or_default().to_string(),
            related[0]["oracle_strength"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        ));
    }
    if grips.is_empty() {
        return Err(format!("no seams on over: {report}"));
    }
    Ok(grips)
}

const MASKED_SUMMARY: &str = "discards or masks the call's value";

#[test]
fn a_helper_that_never_reads_its_argument_masks_the_owner_value_in_diff_scope() -> Result<(), String>
{
    for body in [
        "assert_eq!(ignore(over(10)), true);",
        "assert_eq!(wild(over(10)), true);",
        "assert_eq!(unread(over(10)), true);",
        "assert_eq!(unread::<bool>(over(10)), true);",
        "assert_eq!(dropped(over(10)), true);",
        // #17276: `r#ignore` is the identifier `ignore`.
        "assert_eq!(r#ignore(over(10)), true);",
        // #17711: a binding whose scope does not hold the call.
        "let _ = |ignore: u8| ignore; assert_eq!(ignore(over(10)), true);",
        "match Some(1) { Some(ignore) => { let _ = ignore; } None => {} } assert_eq!(ignore(over(10)), true);",
        // #14508: a closure parameter is not a second `let` of the local.
        "let r = ignore(over(10)); let _ = |r: u8| r; assert_eq!(r, true);",
        // The two-argument control already reads masked (#14206).
        "assert_eq!(first(true, over(10)), true);",
    ] {
        let (class, summary) = predicate_finding(TAIL, body)?;
        assert_eq!(class, "weakly_exposed", "{body}: {summary}");
        assert!(summary.contains(MASKED_SUMMARY), "{body}: {summary}");
    }
    Ok(())
}

#[test]
fn a_helper_that_reads_its_argument_or_cannot_be_resolved_keeps_the_forwarding_reading()
-> Result<(), String> {
    // The forwarding reading is not masked (#14206). A helper this file
    // declares once and that hands its argument on carries the owner's value;
    // one the reader cannot resolve or follow carries no #12010 sink identity
    // and reads weak without the masked summary (#17712).
    for (body, class) in [
        ("assert_eq!(keep(over(10)), true);", "exposed"),
        ("assert_eq!(negate(over(10)), false);", "exposed"),
        ("assert_eq!(render(over(10)), \"true\");", "weakly_exposed"),
        (
            "assert_eq!(discard_then_keep(over(10)), true);",
            "weakly_exposed",
        ),
        // Two items named `twice` in the file: not resolved, so not masked.
        ("assert_eq!(twice(over(10)), true);", "weakly_exposed"),
        // A local closure shadows the file's helper of the same name.
        (
            "let ignore = |v: bool| v; assert_eq!(ignore(over(10)), true);",
            "weakly_exposed",
        ),
        // #17276: a deferred `let`, or a raw-spelled local, shadows too.
        (
            "let ignore; ignore = |v: bool| v; assert_eq!(ignore(over(10)), true);",
            "weakly_exposed",
        ),
        (
            "let r#ignore = |v: bool| v; assert_eq!(r#ignore(over(10)), true);",
            "weakly_exposed",
        ),
        // #17711: a closure parameter whose body holds the call.
        (
            "let check = |ignore: fn(bool) -> bool| assert_eq!(ignore(over(10)), true); check(|v| v);",
            // #17712: the joined identity gate resolves no helper body here either.
            "weakly_exposed",
        ),
        // A path-qualified call is not read through the file's helper.
        (
            "assert_eq!(self::ignore(over(10)), true);",
            "weakly_exposed",
        ),
        ("assert_eq!(over(10), true);", "exposed"),
    ] {
        let (found, summary) = predicate_finding(TAIL, body)?;
        assert_eq!(found, class, "{body}: {summary}");
        assert!(!summary.contains(MASKED_SUMMARY), "{body}: {summary}");
    }
    Ok(())
}

/// #17276: a glob import can bring the called helper from another file, so
/// the file's ignoring decoy of that name is not read; without the glob it
/// is.
#[test]
fn a_glob_imported_helper_keeps_the_forwarding_reading() -> Result<(), String> {
    let body = "assert_eq!(pass(over(10)), true);";
    // The #12010 identity gate resolves no helper body, so the glob-imported
    // helper reads weak, but not masked (#17712).
    let (class, summary) = predicate_finding_in(TAIL, &GLOB_FORWARDING, body)?;
    assert_eq!(class, "weakly_exposed", "glob: {summary}");
    assert!(!summary.contains(MASKED_SUMMARY), "glob: {summary}");
    let (class, summary) = predicate_finding_in(TAIL, &LOCAL_ONLY, body)?;
    assert_eq!(class, "weakly_exposed", "local: {summary}");
    assert!(summary.contains(MASKED_SUMMARY), "local: {summary}");
    Ok(())
}

#[test]
fn a_helper_that_never_reads_its_argument_cannot_strongly_grip_either_tail_seam()
-> Result<(), String> {
    for body in [
        "assert_eq!(ignore(over(10)), true);",
        "assert_eq!(wild(over(10)), true);",
        "assert_eq!(first(true, over(10)), true);",
    ] {
        for (seam, grip, strength) in repo_grips(TAIL, body)? {
            assert_eq!(
                (grip.as_str(), strength.as_str()),
                ("weakly_gripped", "weak"),
                "{body}: {seam}"
            );
        }
    }
    for body in [
        "assert_eq!(keep(over(10)), true);",
        "assert_eq!(over(10), true);",
    ] {
        for (seam, grip, strength) in repo_grips(TAIL, body)? {
            assert_eq!(
                (grip.as_str(), strength.as_str()),
                ("strongly_gripped", "strong"),
                "{body}: {seam}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_masked_assertion_cannot_strongly_grip_an_if_condition_predicate() -> Result<(), String> {
    for owner in [IF_TAIL, ELSE_IF_TAIL, IF_COMPUTED_BRANCH, IF_CONST_BRANCH] {
        for body in [
            "assert_eq!(Some(over(10)).is_some(), true);",
            "assert_eq!({ over(10); true }, true);",
            "assert_eq!(ignore(over(10)), true);",
        ] {
            let grips = repo_grips(owner, body)?;
            let changed = grips
                .iter()
                .find(|(seam, _, _)| seam == "predicate_boundary qty >= 10")
                .ok_or_else(|| format!("no changed seam: {grips:?}"))?;
            assert_ne!(
                changed.1, "strongly_gripped",
                "{} / {body}: {grips:?}",
                owner.0
            );
            assert_eq!(changed.2, "weak", "{} / {body}: {grips:?}", owner.0);
        }
    }
    Ok(())
}

#[test]
fn a_masked_assertion_keeps_a_strong_grip_when_the_selected_branch_can_panic() -> Result<(), String>
{
    // Every row is read before the assertion, so a reading that moved names
    // each row it moved.
    let mut weakened = Vec::new();
    for (source, condition) in PANICKING_BRANCHES {
        // The diff is not read at repo scope; only the source matters.
        let grips = repo_grips(
            (source, "-x\n+x\n"),
            "assert_eq!(Some(over(10)).is_some(), true);",
        )?;
        let changed = grips
            .iter()
            .find(|(seam, _, _)| seam == &format!("predicate_boundary {condition}"))
            .ok_or_else(|| format!("no `{condition}` seam: {grips:?}"))?;
        // #17712: on the joined tree the const-pattern row main added with
        // #17711 keeps its strong oracle but reads `weakly_gripped`.
        let grip = if source.contains("if let Some(LIMIT) = WRAP") {
            "weakly_gripped"
        } else {
            "strongly_gripped"
        };
        if (changed.1.as_str(), changed.2.as_str()) != (grip, "strong") {
            weakened.push(format!("{source}: read `{} {}`", changed.1, changed.2));
        }
    }
    assert!(weakened.is_empty(), "{}", weakened.join("\n"));
    Ok(())
}

#[test]
fn an_observing_assertion_keeps_the_if_condition_predicate_strong() -> Result<(), String> {
    for owner in [IF_TAIL, ELSE_IF_TAIL] {
        let grips = repo_grips(owner, "assert_eq!(over(10), true);")?;
        let changed = grips
            .iter()
            .find(|(seam, _, _)| seam.contains("qty >= 10"))
            .ok_or_else(|| format!("no changed seam: {grips:?}"))?;
        assert_eq!(
            (changed.1.as_str(), changed.2.as_str()),
            ("strongly_gripped", "strong"),
            "{}: {grips:?}",
            owner.0
        );
    }
    Ok(())
}

#[test]
fn an_if_tail_with_an_effectful_branch_keeps_its_existing_reading() -> Result<(), String> {
    // Not this gate's shape: the seam keeps the oracle admission it had
    // before #17066, whatever that is, for the masked and observing bodies
    // alike. Pin that the masked body reads the same as the observing one.
    let masked = repo_grips(
        IF_CALLING_BRANCH,
        "assert_eq!(Some(over(10)).is_some(), true);",
    )?;
    let observing = repo_grips(IF_CALLING_BRANCH, "assert_eq!(over(10), true);")?;
    assert_eq!(masked, observing);
    Ok(())
}
