#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
use super::*;

fn parsed(source: &str) -> ra_ap_syntax::SyntaxNode {
    ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT)
        .tree()
        .syntax()
        .clone()
}

#[test]
fn a_file_that_may_rebind_the_root_refuses_it() {
    for source in [
        "use crate as tracing;",
        "use other::log;",
        "use dep::{x, y as tracing};",
        "mod tracing { macro_rules! info { () => {}; } }",
        "mod r#log;",
        "extern crate other as tracing;",
        "use dep::*;",
        "fn f() { use dep::*; }",
        "use super::*;",
        "use {super::*};",
        "generate_tracing!();",
        "mod inner { make_items!(); }",
    ] {
        let file = parsed(source);
        assert!(
            root_may_be_rebound(&file, "tracing") || root_may_be_rebound(&file, "log"),
            "{source}"
        );
    }
    for source in [
        "",
        "use tracing;",
        "use tracing::info;",
        "use log::{warn, error};",
        "extern crate tracing;",
        "fn f() { tracing::info!(\"x\"); }",
        "mod other { pub fn g() {} }",
        // A glob of this file's own module adds no binding the scan
        // does not read.
        "mod tests { use super::*; }",
        "use self::*;",
    ] {
        let file = parsed(source);
        assert!(!root_may_be_rebound(&file, "tracing"), "{source}");
        assert!(!root_may_be_rebound(&file, "log"), "{source}");
    }
}

#[test]
fn only_an_exact_audited_leaf_under_a_verified_root_is_trusted() {
    let roots = ["tracing", "anyhow", "serde_json"];
    assert!(is_verified_audited_macro(&["tracing", "info"], &roots));
    assert!(is_verified_audited_macro(&["tracing", "error"], &roots));
    assert!(is_verified_audited_macro(&["anyhow", "anyhow"], &roots));
    assert!(is_verified_audited_macro(&["serde_json", "json"], &roots));
    for segments in [
        &["log", "info"][..],
        &["tracing", "event"],
        &["tracing", "info_span"],
        &["tracing", "r#info"],
        &["info"],
        &["dep", "tracing", "info"],
        // bail! and ensure! return; a leaf audited under another root
        // is not audited here.
        &["anyhow", "bail"],
        &["anyhow", "ensure"],
        &["anyhow", "json"],
        &["serde_json", "anyhow"],
        &["serde_json", "json_internal"],
    ] {
        assert!(!is_verified_audited_macro(segments, &roots), "{segments:?}");
    }
}

#[test]
fn a_callee_in_the_arguments_is_a_mention() {
    let body = "tracing::info!(\"x\", is_bulk(qty)); tracing::info!(qty)";
    let first = body.find('(').unwrap_or_default();
    assert!(arguments_mention(body, first, "is_bulk"));
    let second = body.rfind('(').unwrap_or_default();
    assert!(!arguments_mention(body, second, "is_bulk"));
    // A longer identifier is not the callee; an unclosed list is.
    let longer = "tracing::info!(is_bulky)";
    assert!(!arguments_mention(
        longer,
        longer.find('(').unwrap_or_default(),
        "is_bulk"
    ));
    let open = "tracing::info!(qty";
    assert!(arguments_mention(
        open,
        open.find('(').unwrap_or_default(),
        "is_bulk"
    ));
}

/// One crate whose `src/lib.rs` is `lib` and whose `src/other.rs` spells
/// `extern` and `anyhow` without renaming a crate.
fn indexed(name: &str, lib: &str) -> Result<RustIndex, Box<dyn std::error::Error>> {
    use std::path::PathBuf;

    let root = std::env::temp_dir().join(format!(
        "ripr-extern-alias-{name}-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='t'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nanyhow='1'\n",
    )?;
    std::fs::write(root.join("src/lib.rs"), lib)?;
    std::fs::write(
        root.join("src/other.rs"),
        "extern \"C\" fn hook() {}\npub fn fails() -> anyhow::Error {\n    anyhow::anyhow!(\"no\")\n}\n",
    )?;
    let files = ["src/lib.rs", "src/other.rs"].map(PathBuf::from);
    let index = crate::analysis::facts::build_index(&root, &files);
    let _ = std::fs::remove_dir_all(&root);
    Ok(index?)
}

/// #23783: the whole-index scan for an `extern crate .. as root;` rename
/// runs once per root for an index, whatever it answers, and a second index
/// is scanned for itself.
#[test]
fn the_alias_scan_runs_once_per_root_and_index() -> Result<(), Box<dyn std::error::Error>> {
    let scans = || ALIAS_SCANS.with(std::cell::Cell::get);

    let plain = indexed("plain", "mod other;\npub fn lib() {}\n")?;
    let renamed = indexed(
        "renamed",
        "extern crate self as anyhow;\nmod other;\npub fn lib() {}\n",
    )?;
    let start = scans();
    for _ in 0..3 {
        assert!(!extern_crate_alias_anywhere(&plain, "anyhow"));
        assert_eq!(
            extern_crate_alias_anywhere(&plain, "anyhow"),
            scan_for_extern_crate_alias(&plain, "anyhow"),
        );
    }
    // Three direct scans above, and one kept answer.
    assert_eq!(scans() - start, 4);

    let start = scans();
    for _ in 0..3 {
        assert!(extern_crate_alias_anywhere(&renamed, "anyhow"));
        assert!(!extern_crate_alias_anywhere(&renamed, "tracing"));
    }
    assert_eq!(scans() - start, 2, "one scan for each root asked");
    // The first index's answer is still its own.
    assert!(!extern_crate_alias_anywhere(&plain, "anyhow"));
    assert_eq!(scans() - start, 2);
    Ok(())
}

/// A kept `false` must not outlive the index it read: a file added to the
/// index with the rename is seen by the next question, and removing it is
/// seen too. A kept `false` after the rename arrives would trust the root.
#[test]
fn a_file_change_in_the_index_asks_the_alias_scan_again() -> Result<(), Box<dyn std::error::Error>>
{
    use std::path::PathBuf;

    let mut index = indexed("changed", "mod other;\npub fn lib() {}\n")?;
    assert!(!extern_crate_alias_anywhere(&index, "anyhow"));

    let added = PathBuf::from("src/added.rs");
    let facts = crate::analysis::facts::FileFacts {
        path: added.clone(),
        source: "extern crate self as anyhow;\n".into(),
        ..Default::default()
    };
    index.insert_file(added.clone(), facts, false);
    assert!(extern_crate_alias_anywhere(&index, "anyhow"));

    assert!(index.remove_file(&added));
    assert!(!extern_crate_alias_anywhere(&index, "anyhow"));
    Ok(())
}
