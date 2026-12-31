//! `#[cfg_attr(.., path = "..")] mod name;` loads one of a few files. Only
//! those lose their place in a crate, not the whole workspace (#23237;
//! RIPR-SPEC-0197).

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
/// Macros of a crate ripr cannot read: a doubt for the crate that holds it.
const FOREIGN: &str = "#[macro_use]\nextern crate other;\n";
const BY_FEATURE: &str = "#[cfg_attr(feature = \"a\", path = \"first.rs\")]\n#[cfg_attr(feature = \"b\", path = \"second.rs\")]\nmod imp;\n";
const SHADOW: &str = "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n";

/// The class of `n > 5` to `n >= 5` in the package `app`, beside the package
/// `tool` with these files. The first line of `tool` changes too, so ripr reads
/// both packages.
fn class(tool: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-conditional-module-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest =
        |name: &str| format!("[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2021'\n");
    let mut files = vec![
        (
            "Cargo.toml".to_string(),
            "[workspace]\nresolver = '2'\nmembers = ['app', 'tool']\n".to_string(),
        ),
        ("app/Cargo.toml".to_string(), manifest("app")),
        ("app/src/lib.rs".to_string(), LIBRARY.to_string()),
        ("tool/Cargo.toml".to_string(), manifest("tool")),
        (
            "change.diff".to_string(),
            "diff --git a/app/src/lib.rs b/app/src/lib.rs\n--- a/app/src/lib.rs\n+++ b/app/src/lib.rs\n@@ -2 +2 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\ndiff --git a/tool/src/lib.rs b/tool/src/lib.rs\n--- a/tool/src/lib.rs\n+++ b/tool/src/lib.rs\n@@ -1 +1 @@\n-#[macro_use(one)]\n+#[macro_use]\n".to_string(),
        ),
    ];
    files.extend(
        tool.iter()
            .map(|(path, text)| (format!("tool/{path}"), (*text).to_string())),
    );
    for (name, text) in files {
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
fn a_module_chosen_by_configuration_leaves_other_crates_placed() -> Result<(), String> {
    let library = format!("{FOREIGN}{BY_FEATURE}");
    let nested = "pub mod deep;\n";
    for (first, extra) in [
        ("pub fn f() {}\n", ("src/unused.rs", "")),
        // A chosen file may have modules, all below its directory.
        (nested, ("src/deep.rs", "pub fn d() {}\n")),
        // The default file is a choice too.
        ("pub fn f() {}\n", ("src/imp.rs", "pub fn i() {}\n")),
    ] {
        let files = [
            ("src/lib.rs", library.as_str()),
            ("src/first.rs", first),
            ("src/second.rs", "pub fn f() {}\n"),
            extra,
        ];
        assert_eq!(class(&files)?, "exposed", "{files:?}");
    }
    // Generated code stays in its package, as in Embassy's drivers (#23287).
    let output = "pub mod pac { include!(concat!(env!(\"OUT_DIR\"), \"/_generated.rs\")); }\n";
    let mut files = vec![
        ("src/lib.rs", library.as_str()),
        ("src/first.rs", output),
        ("src/second.rs", "pub fn f() {}\n"),
        ("build.rs", "fn main() {}\n"),
    ];
    assert_eq!(class(&files)?, "exposed");
    // Unless the build script may load another file through it.
    files[3].1 = "fn main() { write(\"#[path = \\\"/app/src/lib.rs\\\"] mod app;\"); }\n";
    assert_ne!(class(&files)?, "exposed");
    // In a test folder, as Diesel's command line tool has it.
    let files = [
        ("src/lib.rs", FOREIGN),
        ("tests/all/main.rs", "mod support;\n"),
        ("tests/all/support/mod.rs", BY_FEATURE),
        ("tests/all/support/first.rs", "pub fn f() {}\n"),
        ("tests/all/support/second.rs", "pub fn f() {}\n"),
    ];
    assert_eq!(class(&files)?, "exposed");
    Ok(())
}

#[test]
fn a_choice_that_cannot_be_written_down_leaves_every_file_unplaced() -> Result<(), String> {
    let library = format!("{FOREIGN}{BY_FEATURE}");
    let computed =
        format!("{FOREIGN}#[cfg_attr(unix, path = concat!(\"fir\", \"st.rs\"))]\nmod imp;\n");
    let plain = "pub fn f() {}\n";
    for (library, first, second) in [
        // One of the files is not there.
        (library.as_str(), plain, None),
        // One loads another file by its own path.
        (
            library.as_str(),
            "#[path = \"../../app/src/lib.rs\"]\nmod app;\n",
            Some(plain),
        ),
        (
            library.as_str(),
            "include!(\"../../app/src/lib.rs\");\n",
            Some(plain),
        ),
        (computed.as_str(), plain, Some(plain)),
        // One exports a macro that replaces the assertion.
        (library.as_str(), SHADOW, Some(plain)),
    ] {
        let mut files = vec![("src/lib.rs", library), ("src/first.rs", first)];
        files.extend(second.map(|text| ("src/second.rs", text)));
        assert_ne!(class(&files)?, "exposed", "{files:?}");
    }
    Ok(())
}
