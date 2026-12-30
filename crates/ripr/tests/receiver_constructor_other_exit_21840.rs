//! #21840: a changed `Some(V::new(..))` tail is not observed by a test that
//! leaves before it, even when the test builds its receiver or argument
//! inside the assertion with the constructor the tail calls. A test that
//! reaches the tail and pins its value keeps `exposed`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"ver\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const TYPE: &str = "#[derive(Debug, PartialEq)]\npub struct Version { pub major: u64, pub minor: u64 }\nimpl Version {\n    pub fn new(major: u64, minor: u64) -> Self { Version { major, minor } }\n}\n";

/// One owner: the lines before the changed tail, the two tails and the rest.
struct Owner {
    head: &'static str,
    before: &'static str,
    after: &'static str,
    foot: &'static str,
}

const TRY: Owner = Owner {
    head: "impl Version {\n    pub fn next(&self) -> Option<Self> {\n        let b = self.minor.checked_add(1)?;\n",
    before: "        Some(Version::new(b, 0))\n",
    after: "        Some(Version::new(self.major, b))\n",
    foot: "    }\n}\n",
};

/// #22270: `step` builds the receiver with `Version::new` before calling `next`.
const STEP_ENTRY: Owner = Owner {
    head: "impl Version {\n    pub fn next(&self) -> Option<Self> {\n        let b = self.minor.checked_add(1)?;\n",
    before: "        Some(Version::new(b, 0))\n",
    after: "        Some(Version::new(self.major, b))\n",
    foot: "    }\n    pub fn step(&self) -> Option<Self> {\n        Version::new(self.major, self.minor).next()\n    }\n}\n",
};

/// #22270: `step` builds the receiver with a record literal before calling `next`.
const STEP_RECORD_ENTRY: Owner = Owner {
    head: "impl Version {\n    pub fn next(&self) -> Option<Self> {\n        let b = self.minor.checked_add(1)?;\n",
    before: "        Some(Version::new(b, 0))\n",
    after: "        Some(Version::new(self.major, b))\n",
    foot: "    }\n    pub fn step(&self) -> Option<Self> {\n        let v = Version { major: self.major, minor: self.minor };\n        v.next()\n    }\n}\n",
};

const GUARD: Owner = Owner {
    head: "impl Version {\n    pub fn next(&self) -> Option<Self> {\n        if self.minor > 9 {\n            return None;\n        }\n        let b = self.minor + 1;\n",
    ..TRY
};

const RECORD: Owner = Owner {
    before: "        Some(Version { major: b, minor: 0 })\n",
    after: "        Some(Version { major: 7, minor: b })\n",
    ..TRY
};

const NUMBER: Owner = Owner {
    head: "impl Version {\n    pub fn cap(&self) -> Option<u64> {\n        self.minor.checked_add(1)?;\n",
    before: "        Some(200)\n",
    after: "        Some(100)\n",
    ..TRY
};

const FREE: Owner = Owner {
    head: "pub fn next_of(v: &Version) -> Option<Version> {\n    let b = v.minor.checked_add(1)?;\n",
    before: "    Some(Version::new(b, 0))\n",
    after: "    Some(Version::new(v.major, b))\n",
    foot: "}\n",
};

/// No call of this owner can leave before the changed line.
const STRAIGHT: Owner = Owner {
    head: "impl Version {\n    pub fn make(n: u64) -> Version {\n",
    before: "        Version::new(n, 0)\n",
    after: "        Version::new(n % 360, 0)\n",
    foot: "    }\n    pub fn norm(&self) -> Version { Version { major: self.major % 360, minor: 0 } }\n}\n",
};

/// The class of each finding on the changed tail, given the statements of
/// the one test. `whole` puts the whole owner in the diff.
fn classes(owner: &Owner, test: &str, whole: bool) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-receiver-constructor-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).map_err(|error| error.to_string())?;
    let scratch = Scratch(path);
    let root = &scratch.0;
    let above = format!("{TYPE}{}", owner.head);
    let line = above.lines().count() + 1;
    let source = format!(
        "{above}{}{}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pins() {{\n        {test}\n    }}\n}}\n",
        owner.after, owner.foot
    );
    let diff = if whole {
        let start = TYPE.lines().count();
        let added = format!("{}{}{}", owner.head, owner.after, owner.foot);
        let lines: String = added.lines().map(|line| format!("+{line}\n")).collect();
        format!(
            "@@ -{start},0 +{},{} @@\n{lines}",
            start + 1,
            added.lines().count()
        )
    } else {
        format!("@@ -{line} +{line} @@\n-{}+{}", owner.before, owner.after)
    };
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(
        &diff_file,
        format!("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{diff}"),
    )
    .map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .map(|finding| {
            format!(
                "{} {}",
                finding["probe"]["family"].as_str().unwrap_or(""),
                finding["classification"].as_str().unwrap_or("")
            )
        })
        .collect())
}

const MAX: &str = "assert_eq!(Version::new(1, u64::MAX).next(), None);";

#[test]
fn a_constructor_in_the_owner_call_input_does_not_observe_the_tail() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (name, owner, test, whole) in [
        ("inline receiver", &TRY, MAX, false),
        ("inline receiver, new method", &TRY, MAX, true),
        (
            "guard",
            &GUARD,
            "assert_eq!(Version::new(1, 10).next(), None);",
            false,
        ),
        (
            "path call",
            &TRY,
            "assert_eq!(Version::next(&Version::new(1, u64::MAX)), None);",
            false,
        ),
        (
            "record receiver",
            &RECORD,
            "assert_eq!(Version { major: 1, minor: u64::MAX }.next(), None);",
            false,
        ),
        (
            "number",
            &NUMBER,
            "assert_eq!(Version::new(100, u64::MAX).cap(), None);",
            false,
        ),
        (
            "argument",
            &FREE,
            "assert_eq!(next_of(&Version::new(1, u64::MAX)), None);",
            false,
        ),
        (
            "replaced result",
            &TRY,
            "assert_eq!(Version::new(1, u64::MAX).next().map(|v| v.minor).or(Some(3)), Some(3));",
            false,
        ),
        (
            "bound receiver",
            &TRY,
            "let v = Version::new(1, u64::MAX);\n        assert_eq!(v.next(), None);",
            false,
        ),
        (
            "step entry",
            &STEP_ENTRY,
            "assert_eq!(Version::new(1, u64::MAX).step(), None);",
            false,
        ),
    ] {
        let got = classes(owner, test, whole)?;
        if !got
            .iter()
            .any(|class| class == "return_value weakly_exposed")
            || got.iter().any(|class| class.ends_with(" exposed"))
        {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected weakly_exposed:\n{}", wrong.join("\n")))
    }
}

#[test]
fn a_test_that_reaches_the_tail_and_pins_it_stays_exposed() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (name, owner, test) in [
        (
            "inline receiver",
            &TRY,
            "assert_eq!(Version::new(1, 2).next(), Some(Version::new(1, 3)));",
        ),
        (
            "bound receiver",
            &TRY,
            "let v = Version::new(1, 2);\n        assert_eq!(v.next(), Some(Version::new(1, 3)));",
        ),
        (
            "bound result",
            &TRY,
            "let got = Version::new(1, 2).next();\n        assert_eq!(got, Some(Version::new(1, 3)));",
        ),
        (
            "guard",
            &GUARD,
            "assert_eq!(Version::new(1, 2).next(), Some(Version::new(1, 3)));",
        ),
        (
            "both exits",
            &TRY,
            "assert_eq!(Version::new(1, u64::MAX).next(), None);\n        assert_eq!(Version::new(1, 2).next(), Some(Version::new(1, 3)));",
        ),
        (
            "record receiver",
            &RECORD,
            "assert_eq!(Version { major: 1, minor: 2 }.next(), Some(Version { major: 7, minor: 3 }));",
        ),
        (
            "number",
            &NUMBER,
            "assert_eq!(Version::new(100, 2).cap(), Some(100));",
        ),
        (
            "argument",
            &FREE,
            "assert_eq!(next_of(&Version::new(1, 2)), Some(Version::new(1, 3)));",
        ),
        (
            "unwrapped field",
            &TRY,
            "assert_eq!(Version::new(1, 2).next().unwrap().minor, 3);",
        ),
        (
            "mapped field",
            &TRY,
            "assert_eq!(Version::new(1, 2).next().map(|v| v.minor), Some(3));",
        ),
        (
            "both exits in an array",
            &TRY,
            "assert_eq!([Version::new(1, 2).next(), Version::new(1, u64::MAX).next()], [Some(Version { major: 1, minor: 3 }), None]);",
        ),
        (
            "no other exit",
            &STRAIGHT,
            "assert_eq!(Version::make(370).norm(), Version::make(370));",
        ),
        (
            "step entry reaches tail",
            &STEP_ENTRY,
            "assert_eq!(Version::new(1, 2).step(), Some(Version::new(1, 3)));",
        ),
    ] {
        let got = classes(owner, test, false)?;
        if !got.iter().any(|class| class == "return_value exposed") {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected exposed:\n{}", wrong.join("\n")))
    }
}

#[test]
fn step_record_entry_overflow_via_step_is_not_exposed() -> Result<(), String> {
    let got = classes(
        &STEP_RECORD_ENTRY,
        "assert_eq!(Version::new(1, u64::MAX).step(), None);",
        false,
    )?;
    if got.iter().any(|class| class.ends_with(" exposed")) {
        return Err(format!("expected no exposed, got {got:?}"));
    }
    Ok(())
}

#[test]
fn step_record_direct_next_overflow_is_not_exposed() -> Result<(), String> {
    let got = classes(&STEP_RECORD_ENTRY, MAX, false)?;
    if got.iter().any(|class| class.ends_with(" exposed")) {
        return Err(format!("expected no exposed, got {got:?}"));
    }
    Ok(())
}
