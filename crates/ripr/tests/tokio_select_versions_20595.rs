//! #20595, #23459: an `assert_eq!` inside a `tokio::select!` never stops the
//! reading of the other tests, whichever tokio the lockfile holds. Whether each test notices the edit was checked with `cargo test`
//! on both versions (tokio 1.47.5). Static evidence only.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const SELECT: &str = "    #[tokio::test]\n    async fn first_ready() {\n        tokio::select! {\n            v = async { 1u32 } => { assert_eq!(v, 1); }\n            _ = std::future::pending::<()>() => {}\n        }\n    }\n";

fn classes(name: &str, tokio: &str, input: u32) -> Result<Vec<String>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tokio_select_versions_20595")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let expected = input >= 10;
    for (file, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ntokio = { version = \"1\", features = [\"full\"] }\n\n[workspace]\n".to_string(),
        ),
        (
            "Cargo.lock",
            format!("version = 4\n\n[[package]]\nname = \"tokio\"\nversion = \"{tokio}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"),
        ),
        (
            "src/lib.rs",
            format!("pub fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn plain() {{\n        assert_eq!(over({input}), {expected});\n    }}\n\n{SELECT}}}\n"),
        ),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    qty > 10\n+    qty >= 10\n".to_string(),
        ),
    ] {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .iter()
        .map(|finding| finding.class.as_str().to_string())
        .collect())
}

#[test]
fn a_select_of_a_read_tokio_release_leaves_other_assertions_readable() -> Result<(), String> {
    for tokio in ["1.0.0", "1.38.0", "1.47.5", "1.54.1", "1.55.1"] {
        let found = classes(&format!("boundary-{tokio}"), tokio, 10)?;
        assert!(
            !found.is_empty() && found.iter().all(|class| class == "exposed"),
            "tokio {tokio}: {found:?}"
        );
        // 5 is below the boundary on both versions, so this test is blind.
        let found = classes(&format!("blind-{tokio}"), tokio, 5)?;
        assert!(
            !found.is_empty() && !found.iter().any(|class| class == "exposed"),
            "tokio {tokio}, blind test: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_select_of_a_release_nobody_read_leaves_other_tests_readable() -> Result<(), String> {
    let found = classes("unread", "1.99.0", 10)?;
    assert!(
        !found.is_empty() && found.iter().all(|class| class == "exposed"),
        "{found:?}"
    );
    let found = classes("unread-blind", "1.99.0", 5)?;
    assert!(
        !found.is_empty() && !found.iter().any(|class| class == "exposed"),
        "blind test: {found:?}"
    );
    Ok(())
}
