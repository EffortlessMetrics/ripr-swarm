//! What a file that does not parse, an unresolved `#[macro_use]` module or a
//! macro of its own named `pin!` may do to an assertion stays in the crate that
//! holds it (#23182; RIPR-SPEC-0197), and one that no crate compiles has none
//! (#23286).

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
/// with `tail`, beside the package `bench` that depends on it, when the file
/// `path` holds `held`.
fn class(tail: &str, path: &str, held: &str) -> Result<String, String> {
    class_with(tail, &[(path, held)])
}

fn class_with(tail: &str, files: &[(&str, &str)]) -> Result<String, String> {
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
            "[package]\nname = 'bench'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\napp = { path = '../app' }\n",
        ),
        ("bench/src/lib.rs", "mod ssr;\n"),
        ("bench/src/ssr.rs", "\n"),
        (
            "change.diff",
            "diff --git a/app/src/lib.rs b/app/src/lib.rs\n--- a/app/src/lib.rs\n+++ b/app/src/lib.rs\n@@ -2 +2 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\n",
        ),
    ]
    .iter()
    .chain(files)
    {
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

const SSR: &str = "bench/src/ssr.rs";

#[test]
fn a_file_that_does_not_parse_keeps_the_doubt_in_its_crate() -> Result<(), String> {
    assert_eq!(class("", SSR, BROKEN)?, "exposed");
    assert_eq!(class("", "bench/src/lib.rs", BROKEN)?, "exposed");
    // One that may mount a file ripr then cannot place reaches every crate.
    for mount in ["mod other;\n", "include!(\"other.rs\");\n"] {
        assert_ne!(
            class("", SSR, &format!("{BROKEN}{mount}"))?,
            "exposed",
            "{mount}"
        );
    }
    // The same file in the crate of the test may bind the assertion.
    assert_ne!(class("mod ssr;\n", "app/src/ssr.rs", BROKEN)?, "exposed");
    // So may what the test's own crate takes from the other one.
    for taken in [
        "#[macro_use]\nextern crate bench;\n",
        "use bench::assert_eq;\n",
    ] {
        assert_ne!(class(taken, SSR, BROKEN)?, "exposed", "{taken}");
    }
    // A file another crate mounts belongs to that crate as well.
    assert_ne!(
        class(
            "#[path = \"../../bench/src/ssr.rs\"]\nmod ssr;\n",
            SSR,
            BROKEN
        )?,
        "exposed"
    );
    Ok(())
}

/// Test data, such as the inputs of rustfix (#23286).
#[test]
fn a_file_that_no_crate_compiles_takes_no_credit() -> Result<(), String> {
    for file in ["bench/tests/data/E0178.rs", "bench/src/unnamed.rs"] {
        assert_eq!(class("", file, BROKEN)?, "exposed", "{file}");
    }
    // A test that reads the file as text does not compile it.
    let reads = "#[test]\nfn t() { run(\"data/E0178.rs\"); }\n";
    assert_eq!(
        class(reads, "bench/tests/data/E0178.rs", BROKEN)?,
        "exposed"
    );
    // A macro may declare the module from its argument.
    let mounts = "macro_rules! load { ($n:ident) => { mod $n; } }\nload!(unnamed);\n";
    assert_ne!(class(mounts, "app/src/unnamed.rs", BROKEN)?, "exposed");
    // Cargo builds a file directly below `tests`; here its crate stays apart.
    assert_eq!(class("", "bench/tests/it.rs", BROKEN)?, "exposed");
    Ok(())
}

#[test]
fn an_unread_module_and_an_own_pin_macro_stay_in_their_crate() -> Result<(), String> {
    for held in [
        // serde's `#[cfg(docsrs)] #[macro_use] #[path = ..] mod crate_root;`
        "#[macro_use]\n#[path = \"core/crate_root.rs\"]\nmod crate_root;\n",
        // tokio's own `pin!`
        "#[macro_export]\nmacro_rules! pin { ($($x:ident),*) => { $( let mut $x = $x; )* }; ($($t:tt)*) => { $($t)* }; }\n",
    ] {
        assert_eq!(class("", SSR, held)?, "exposed", "{held}");
        assert_ne!(class(held, SSR, "\n")?, "exposed", "{held}");
    }
    Ok(())
}

/// PyO3's `tests/ui/forbid_unsafe.rs`, a case for `trybuild` (#23307).
#[test]
fn a_case_that_no_crate_compiles_is_no_crate_of_the_file_it_loads() -> Result<(), String> {
    let bare = (SSR, "#![no_implicit_prelude]\n");
    let case = "#[path = \"../../src/ssr.rs\"]\nmod ssr;\nfn main() {}\n";
    let runs = "#[test]\nfn ui() { cases(\"tests/ui/case.rs\"); }\n";
    let ui = [
        bare,
        ("bench/tests/ui/case.rs", case),
        ("bench/tests/run.rs", runs),
    ];
    assert_eq!(class_with("", &ui)?, "exposed");
    // What the case itself binds stays there too.
    let own = "macro_rules! assert_eq { ($($t:tt)*) => {}; }\nfn main() {}\n";
    assert_eq!(class("", "bench/tests/ui/case.rs", own)?, "exposed");
    // wasm-bindgen's `ui-tests/crate.rs` and `ui-tests/ignore.rs`, beside a
    // macro that may load files.
    let macros = "macro_rules! load { ($n:ident) => { mod $n {} } }\npub use crate::rate as ignore;\npub const WORD: &str = \"ignore\";\n";
    for case in ["bench/tests/ui/crate.rs", "bench/tests/ui/ignore.rs"] {
        assert_eq!(class(macros, case, own)?, "exposed", "{case}");
    }
    // The same file, loaded by one that a macro declares in the crate of the
    // test.
    let mounts = "macro_rules! load { ($n:ident) => { #[macro_use] mod $n; } }\nload!(unnamed);\n";
    let loads = "#[path = \"../../bench/src/ssr.rs\"]\nmod ssr;\n";
    let unseen = [bare, ("app/src/unnamed.rs", loads)];
    assert_ne!(class_with(mounts, &unseen)?, "exposed");
    assert_ne!(class(mounts, "app/src/unnamed.rs", own)?, "exposed");
    // A macro that names the directory itself, called from another file.
    let joins = "#[macro_export]\nmacro_rules! load { ($n:literal) => { include!(concat!(\"held/\", $n, \".rs\")); } }\n";
    let joined = [(SSR, joins), ("app/src/held/case.rs", own)];
    assert_ne!(class_with("bench::load!(\"case\");\n", &joined)?, "exposed");
    Ok(())
}
