//! #17008: a changed Rust file whose name is not valid UTF-8 is never
//! silently dropped. Git spells such a name C-quoted (`"src/bad\377.rs"`);
//! the diff decoder keeps its raw bytes, and the adapter must name it in a
//! typed limitation rather than count it and report nothing.
use super::RustAdapter;
use crate::analysis::language::LanguageAdapter;
use crate::analysis::{AnalysisMode, AnalysisOptions, diff};
use crate::config::OraclePolicy;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DISCOUNT_SOURCE: &str =
    "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n";

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-rust-non-utf8-{label}-{stamp}-{}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }

    fn write(&self, relative: &Path, text: &str) -> Result<(), String> {
        fs::write(self.0.join(relative), text).map_err(|error| error.to_string())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A one-line predicate change from `>=` to `>`; each side is the path token
/// exactly as git spells it (quoted or not), side prefix included.
fn predicate_change(a_side: &str, b_side: &str) -> String {
    format!(
        "diff --git {a_side} {b_side}\n\
         --- {a_side}\n\
         +++ {b_side}\n\
         @@ -1,3 +1,3 @@\n \
         pub fn discount(total: u32) -> u32 {{\n\
         -    if total >= 100 {{ total - 10 }} else {{ total }}\n\
         +    if total > 100 {{ total - 10 }} else {{ total }}\n \
         }}\n"
    )
}

fn draft_options(root: &Path) -> AnalysisOptions {
    AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
    }
}

#[test]
fn changed_rust_file_with_non_utf8_name_is_named_by_a_limitation() -> Result<(), String> {
    let fixture = Fixture::new("named")?;
    let bad = PathBuf::from(OsStr::from_bytes(b"src/bad\xff.rs"));
    fixture.write(
        Path::new("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    fixture.write(&bad, DISCOUNT_SOURCE)?;
    let diff_text = format!(
        "{}{}",
        predicate_change("a/src/used.rs", "b/src/used.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\"")
    );
    let changed = diff::parse_unified_diff(&diff_text);
    // Fixture construction: the C-quoted header decodes to the raw bytes,
    // not lossy text, and both files carry the predicate edit.
    let parsed = changed
        .iter()
        .map(|file| file.path.as_os_str().as_bytes().to_vec())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        parsed,
        [b"src/bad\xff.rs".to_vec(), b"src/used.rs".to_vec()]
            .into_iter()
            .collect()
    );
    assert!(changed.iter().all(|file| file.added_lines.len() == 1));

    let result = RustAdapter.analyze_diff(
        &draft_options(&fixture.0),
        &OraclePolicy::default(),
        &changed,
    )?;

    let finding_files = result
        .findings
        .iter()
        .map(|finding| {
            let file = &finding.probe.location.file;
            file.strip_prefix(&fixture.0)
                .unwrap_or(file)
                .as_os_str()
                .as_bytes()
                .to_vec()
        })
        .collect::<Vec<_>>();
    assert!(
        finding_files.iter().any(|file| file == b"src/used.rs"),
        "the UTF-8 control must still seed findings"
    );
    assert!(
        finding_files.iter().all(|file| file == b"src/used.rs"),
        "the non-UTF-8 file must seed no finding: {finding_files:?}"
    );
    let named = result
        .limitations
        .iter()
        .filter(|limitation| limitation.path.as_deref() == Some("src/bad%FF.rs"))
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1, "{:?}", result.limitations);
    let limitation = named[0];
    assert_eq!(limitation.affected_items, Some(1));
    assert!(
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("not valid UTF-8")),
        "{limitation:?}"
    );
    assert!(
        limitation.recovery.detail.contains("src/bad%FF.rs")
            && limitation.recovery.detail.contains("Rename the file"),
        "{limitation:?}"
    );
    // The UTF-8 control earns no such limitation.
    assert!(
        result
            .limitations
            .iter()
            .all(|limitation| limitation.path.as_deref() != Some("src/used.rs")),
        "{:?}",
        result.limitations
    );
    Ok(())
}

/// A non-UTF-8 changed file that is absent from the worktree (deleted or not
/// checked out) keeps only the absent-file limitation: its name never reached
/// the adapter's lossy keys, and "rename the file" is wrong advice for a file
/// that is not there. The absent set is keyed by lossy text, so the exclusion
/// must compare through the same key.
#[test]
fn absent_non_utf8_changed_file_keeps_only_the_absent_limitation() -> Result<(), String> {
    let fixture = Fixture::new("absent")?;
    fixture.write(
        Path::new("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    // Fixture construction: the non-UTF-8 file is in the diff but not on disk.
    let bad = PathBuf::from(OsStr::from_bytes(b"src/bad\xff.rs"));
    assert!(!fixture.0.join(&bad).exists());
    let diff_text = format!(
        "{}{}",
        predicate_change("a/src/used.rs", "b/src/used.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\"")
    );
    let changed = diff::parse_unified_diff(&diff_text);
    assert!(
        changed
            .iter()
            .any(|file| file.path.as_os_str().as_bytes() == b"src/bad\xff.rs")
    );

    let result = RustAdapter.analyze_diff(
        &draft_options(&fixture.0),
        &OraclePolicy::default(),
        &changed,
    )?;

    let non_utf8_named = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("not valid UTF-8"))
        })
        .count();
    assert_eq!(non_utf8_named, 0, "{:?}", result.limitations);
    let absent = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
        })
        .count();
    assert_eq!(absent, 1, "{:?}", result.limitations);
    Ok(())
}
