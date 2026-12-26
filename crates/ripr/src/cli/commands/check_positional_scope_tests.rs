#![cfg(not(ripr_lib_test_skip = "cli"))]
//! Decision table of the positional PATH binder (#17936): which spellings are
//! rewritten to a repository-relative pattern, which keep their root-relative
//! meaning, and which are refused. Directories are passed in, so no test
//! changes the process current directory.

use super::super::tests::unique_command_test_dir;
use super::*;

/// `repo/` with `src/eval.rs`, `src/nested/deep.rs`, `eval.rs` at the root
/// and `tests/it.rs`, plus `elsewhere/other.rs` outside the root.
struct Tree {
    base: PathBuf,
    root: PathBuf,
}

impl Tree {
    fn new(label: &str) -> Result<Self, String> {
        let base = unique_command_test_dir(label);
        for file in [
            "repo/src/eval.rs",
            "repo/src/nested/deep.rs",
            "repo/eval.rs",
            "repo/tests/it.rs",
            "elsewhere/other.rs",
        ] {
            let path = base.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            std::fs::write(&path, "pub fn one() -> u8 { 1 }\n").map_err(|err| err.to_string())?;
        }
        let base = std::fs::canonicalize(&base).map_err(|err| err.to_string())?;
        Ok(Self {
            root: base.join("repo"),
            base,
        })
    }

    fn bind_from(&self, cwd: &str, typed: &str) -> Result<String, String> {
        bind_positional_scope_path(typed, &self.root, &self.root.join(cwd))
    }

    fn absolute(&self, relative: &str) -> String {
        self.root.join(relative).to_string_lossy().into_owned()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[test]
fn an_absolute_path_under_the_root_becomes_root_relative() -> Result<(), String> {
    let tree = Tree::new("positional-absolute")?;
    assert_eq!(
        tree.bind_from("", &tree.absolute("src/eval.rs"))?,
        "src/eval.rs"
    );
    // A directory, and a file the diff deletes (absent on disk, under a
    // directory that is absent too), bind the same way.
    assert_eq!(tree.bind_from("src", &tree.absolute("tests"))?, "tests");
    assert_eq!(
        tree.bind_from("", &tree.absolute("gone/dir/removed.rs"))?,
        "gone/dir/removed.rs"
    );
    // `.` and `..` inside the typed path are applied, not matched as text.
    assert_eq!(
        tree.bind_from("", &tree.absolute("src/nested/../eval.rs"))?,
        "src/eval.rs"
    );
    Ok(())
}

#[test]
fn an_absolute_path_through_another_spelling_of_the_root_still_binds() -> Result<(), String> {
    let tree = Tree::new("positional-respelled-root")?;
    // The root as the user passed it need not be the canonical spelling:
    // here it is reached through `src/..`.
    let respelled_root = tree.root.join("src").join("..");
    assert_eq!(
        bind_positional_scope_path(&tree.absolute("src/eval.rs"), &respelled_root, &tree.root)?,
        "src/eval.rs"
    );
    Ok(())
}

#[test]
fn an_absolute_path_outside_the_root_or_naming_it_is_refused() -> Result<(), String> {
    let tree = Tree::new("positional-outside")?;
    let outside = tree.base.join("elsewhere/other.rs");
    let refusal = match tree.bind_from("", &outside.to_string_lossy()) {
        Ok(bound) => return Err(format!("a path outside the root must be refused: {bound}")),
        Err(refusal) => refusal,
    };
    assert!(
        refusal.contains("is outside the analysis root") && refusal.contains("--root <dir>"),
        "{refusal}"
    );
    // A sibling whose name merely starts with the root's name is outside.
    let sibling = format!("{}-backup/src/eval.rs", tree.root.to_string_lossy());
    assert!(
        tree.bind_from("", &sibling)
            .is_err_and(|refusal| refusal.contains("is outside the analysis root"))
    );
    let whole = match tree.bind_from("", &tree.root.to_string_lossy()) {
        Ok(bound) => return Err(format!("the root itself must be refused: {bound}")),
        Err(refusal) => refusal,
    };
    assert!(whole.contains("is the analysis root itself"), "{whole}");
    Ok(())
}

#[test]
fn a_relative_path_is_read_from_a_directory_below_the_root() -> Result<(), String> {
    let tree = Tree::new("positional-relative")?;
    // From `src/`, `eval.rs` exists there: it means `src/eval.rs`, even
    // though a root-level `eval.rs` exists too.
    assert_eq!(tree.bind_from("src", "eval.rs")?, "src/eval.rs");
    assert_eq!(tree.bind_from("src", "./nested")?, "src/nested");
    assert_eq!(tree.bind_from("src/nested", "../eval.rs")?, "src/eval.rs");
    assert_eq!(tree.bind_from("src", "../tests/it.rs")?, "tests/it.rs");
    Ok(())
}

#[test]
fn a_relative_path_keeps_its_root_relative_meaning_otherwise() -> Result<(), String> {
    let tree = Tree::new("positional-root-relative")?;
    // At the root nothing is rewritten.
    assert_eq!(tree.bind_from("", "src/eval.rs")?, "src/eval.rs");
    // From `src/`, a root-relative spelling that names nothing under `src/`
    // is left alone, so existing invocations keep working.
    assert_eq!(tree.bind_from("src", "tests/it.rs")?, "tests/it.rs");
    // So is a file the diff deletes and a glob: neither can be probed.
    assert_eq!(tree.bind_from("src", "removed.rs")?, "removed.rs");
    assert_eq!(tree.bind_from("src", "*.rs")?, "*.rs");
    // A current directory outside the root (an explicit --root elsewhere)
    // never rebinds, even when the name exists there.
    assert_eq!(
        bind_positional_scope_path("other.rs", &tree.root, &tree.base.join("elsewhere"))?,
        "other.rs"
    );
    Ok(())
}

#[test]
fn a_relative_path_climbing_out_of_the_root_is_refused() -> Result<(), String> {
    let tree = Tree::new("positional-climb")?;
    let refusal = match tree.bind_from("src", "../../elsewhere/other.rs") {
        Ok(bound) => return Err(format!("a path above the root must be refused: {bound}")),
        Err(refusal) => refusal,
    };
    assert!(
        refusal.contains("is outside the analysis root"),
        "{refusal}"
    );
    assert!(
        tree.bind_from("src", "..")
            .is_err_and(|refusal| refusal.contains("is the analysis root itself"))
    );
    Ok(())
}
