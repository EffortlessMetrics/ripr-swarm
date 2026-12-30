//! #22721: a changed call inside a `&mut self` method
//! (`store(&mut self.rows, key, value + 1)`) read `exposed` when the test's
//! local had the callee's name (`let mut store = Cache::new()`), because the
//! callee token `store` matched the local in `store.len()`. A local is not the
//! function: the same test with the local renamed read `weakly_exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-local-named-like-callee-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LIB_HEAD: &str = "use std::collections::HashMap;
pub struct Cache {
    rows: HashMap<String, u32>,
}
impl Cache {
    pub fn new() -> Self {
        Self { rows: HashMap::new() }
    }
    pub fn insert(&mut self, key: &str, value: u32) {
";

const LIB_TAIL: &str = "    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn get(&self, key: &str) -> Option<u32> {
        self.rows.get(key).copied()
    }
}
fn store(rows: &mut HashMap<String, u32>, key: &str, value: u32) {
    rows.insert(key.to_string(), value);
}
";

const BEFORE: &str = "        store(&mut self.rows, key, value);";
const AFTER: &str = "        store(&mut self.rows, key, value + 1);";

/// The class of the changed `store(..)` call on line 10 under a unit test
/// whose body is `body`.
fn class_of(body: &str) -> Result<ExposureClass, String> {
    let lib = format!(
        "{LIB_HEAD}{AFTER}\n{LIB_TAIL}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn checks() {{\n        {body}\n    }}\n}}\n"
    );
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,3 +9,3 @@\n     pub fn insert(&mut self, key: &str, value: u32) {{\n-{BEFORE}\n+{AFTER}\n     }}\n"
    );
    let repo = TempRepo::create(&lib, &patch)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let changed: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == 10)
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("{body}: {} findings on line 10", other.len())),
    }
}

fn body(local: &str, read: &str) -> String {
    format!(
        "let mut {local} = Cache::new();\n        {local}.insert(\"a\", 1);\n        assert_eq!({local}.{read}, {expected});",
        expected = if read == "len()" { "1" } else { "Some(1)" }
    )
}

#[test]
fn a_local_named_like_the_changed_callee_reads_as_another_name_does() -> Result<(), String> {
    // `len()` passes on both versions; `get("a")` tells them apart, but only
    // through the stored value, which no token of the changed line names.
    for read in ["len()", "get(\"a\")"] {
        let named = class_of(&body("store", read))?;
        let renamed = class_of(&body("shop", read))?;
        assert_eq!(
            named, renamed,
            "{read}: the local's name decided the reading"
        );
        assert_ne!(
            named,
            ExposureClass::Exposed,
            "{read}: the local `store` is not the changed callee"
        );
    }
    Ok(())
}

#[test]
fn the_changed_fixture_parses_as_one_changed_call() -> Result<(), String> {
    // Fixture control: the probe exists and is linked to the test, so the
    // reading above is about the token, not a missing finding.
    assert_eq!(
        class_of(&body("shop", "len()"))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
