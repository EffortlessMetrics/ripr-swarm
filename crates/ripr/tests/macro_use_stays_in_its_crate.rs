//! A crate that puts `#[macro_use] extern crate ..;` inside a wrapper macro
//! (as gitoxide does) binds macros in that crate only, so the tests
//! of the other workspace members keep credit for their assertions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DIFF: &str = "diff --git a/b/src/lib.rs b/b/src/lib.rs
index 1111111..2222222 100644
--- a/b/src/lib.rs
+++ b/b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn fee(total: u32) -> u32 {
-    total + 4
+    total + 5
 }
";

const FEE: &str = "pub fn fee(total: u32) -> u32 {\n    total + 5\n}\n";

/// The class of `b`'s changed line, beside a member `a` that depends on `b`
/// and wraps `item` in its own macro.
fn class(name: &str, item: &str) -> Result<ExposureClass, String> {
    let test = "use b::fee;\n\n#[test]\nfn adds_the_fee() {\n    assert_eq!(fee(10), 15);\n}\n";
    class_with(name, item, "", &[("b/tests/fee.rs", test)])
}

/// The class of the same line when `b/src/lib.rs` goes on with `rest` and the
/// workspace also holds `files`.
fn class_with(
    name: &str,
    item: &str,
    rest: &str,
    files: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-macro-use-crate-{name}-{}",
        std::process::id()
    )));
    let wrapper = "macro_rules! wrap {\n    ($($item:item)*) => { $($item)* }\n}\n";
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n".to_string(),
        ),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nb = { path = \"../b\" }\ndoc-comment = \"0.3\"\n"
                .to_string(),
        ),
        ("a/src/lib.rs", format!("{wrapper}\nwrap! {{\n    {item}\n}}\n")),
        ("a/src/client.rs", "pub fn get() -> u32 { 1 }\n".to_string()),
        (
            "b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        ),
        ("b/src/lib.rs", format!("{FEE}{rest}")),
        ("diff.patch", DIFF.to_string()),
    ]
    .into_iter()
    .chain(files.iter().map(|(path, text)| (*path, text.to_string())))
    {
        let path = repo.0.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| format!("{path:?}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        findings => Err(format!("one finding expected, got {}", findings.len())),
    }
}

#[test]
fn a_wrapped_extern_crate_leaves_other_members_credited() -> Result<(), String> {
    assert_eq!(
        class("module-only", "pub mod client;")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class(
            "extern-crate",
            "#[cfg(test)]\n    #[macro_use]\n    extern crate doc_comment;\n\n    pub mod client;"
        )?,
        ExposureClass::Exposed
    );
    // `client.rs` exports no macro, and `a` depends on `b`, not `b` on `a`.
    assert_eq!(
        class("module", "#[macro_use]\n    pub mod client;")?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// A test module declared in the same call as the `extern crate` does take
/// the foreign `assert_eq!`: rustc accepts it there.
#[test]
fn a_module_wrapped_with_the_extern_crate_is_not_credited() -> Result<(), String> {
    let gate = "macro_rules! gate {\n    ($($item:item)*) => { $($item)* }\n}\n";
    let routes = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds_the_fee() {\n        assert_eq!(crate::fee(10), 15);\n    }\n}\n";
    let files = [
        ("b/src/routes.rs", routes),
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\", \"other\"]\nresolver = \"2\"\n",
        ),
        (
            "b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nother = { path = \"../other\" }\n",
        ),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "other/src/lib.rs",
            "#[macro_export]\nmacro_rules! assert_eq {\n    ($($any:tt)*) => {};\n}\n",
        ),
    ];
    let taken = format!(
        "{gate}gate! {{\n    #[macro_use]\n    extern crate other;\n    pub mod routes;\n}}\n"
    );
    let class = class_with("same-call", "pub mod client;", &taken, &files)?;
    assert_eq!(class, ExposureClass::StaticUnknown);
    // Without the import the module keeps the standard `assert_eq!`. ripr does
    // not follow a module declared in a macro call, so this is no full credit.
    let plain = format!("{gate}gate! {{\n    pub mod routes;\n}}\n");
    let class = class_with("no-import", "pub mod client;", &plain, &files)?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}
