//! A file that does not parse leaves the assertions of the other crates alone
//! (#23182; RIPR-SPEC-0197).

use ripr::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Lines 1 to 3 hold the changed `rate`, the rest its unit test.
const LIBRARY: &str = "pub fn rate(n: u32) -> u32 {
    if n >= 5 { 1 } else { 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary() {
        assert_eq!(rate(5), 1);
        assert_eq!(rate(4), 0);
    }
}
";

/// The line that keeps Leptos' `benchmarks/src/ssr.rs` from parsing, beside an
/// assertion.
const BROKEN: &str = "static LazyCell<TERA>: Tera = 1;\nfn check() { assert_eq!(1, 1); }\n";

/// The class of `n > 5` to `n >= 5` in the package `app`, whose library ends
/// with `tail`, beside the package `bench`, when the file `broken` does not parse.
fn class(tail: &str, broken: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-unparsed-own-crate-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let library = format!("{LIBRARY}{tail}");
    for (name, text) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['app']\nexclude = ['bench']\n",
        ),
        (
            "app/Cargo.toml",
            "[package]\nname = 'app'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("app/src/lib.rs", library.as_str()),
        (
            "bench/Cargo.toml",
            "[package]\nname = 'bench'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("bench/src/lib.rs", "mod ssr;\n"),
        ("bench/src/ssr.rs", "\n"),
        (broken, BROKEN),
        (
            "change.diff",
            "diff --git a/app/src/lib.rs b/app/src/lib.rs\n--- a/app/src/lib.rs\n+++ b/app/src/lib.rs\n@@ -2 +2 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\n",
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

#[test]
fn a_file_that_does_not_parse_keeps_the_doubt_in_its_crate() -> Result<(), String> {
    assert_eq!(class("", "bench/src/ssr.rs")?, "exposed");
    // The same file in the crate of the test may bind the assertion.
    assert_ne!(class("mod ssr;\n", "app/src/ssr.rs")?, "exposed");
    // So may what the test's own crate takes from the other one.
    for taken in [
        "#[macro_use]\nextern crate bench;\n",
        "use bench::assert_eq;\n",
    ] {
        assert_ne!(class(taken, "bench/src/ssr.rs")?, "exposed", "{taken}");
    }
    // A file another crate mounts belongs to that crate as well.
    assert_ne!(
        class(
            "#[path = \"../../bench/src/ssr.rs\"]\nmod ssr;\n",
            "bench/src/ssr.rs"
        )?,
        "exposed"
    );
    Ok(())
}
