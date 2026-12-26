//! #17008: a changed Rust file whose name is not valid UTF-8 is never
//! silently dropped. Git spells such a name C-quoted (`"src/bad\377.rs"`);
//! the diff decoder keeps its raw bytes, and the adapter must name it in a
//! typed limitation rather than count it and report nothing.
use super::RustAdapter;
use crate::analysis::language::LanguageAdapter;
use crate::analysis::language::LanguageDiffResult;
use crate::analysis::{AnalysisMode, AnalysisOptions, diff};
use crate::analysis_outcome::{AnalysisLimitation, AnalysisLimitationKind};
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
        scip_index_path: None,
        scip_manifest_path: None,
    }
}

const CARGO_TOML: &str = "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n";

fn raw(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

fn analyze(
    fixture: &Fixture,
    diff_text: &str,
) -> Result<(Vec<diff::ChangedFile>, LanguageDiffResult), String> {
    let changed = diff::parse_unified_diff(diff_text);
    let result = RustAdapter.analyze_diff(
        &draft_options(&fixture.0),
        &OraclePolicy::default(),
        &changed,
    )?;
    Ok((changed, result))
}

fn finding_files(fixture: &Fixture, result: &LanguageDiffResult) -> Vec<Vec<u8>> {
    result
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
        .collect()
}

/// The non-UTF-8 name limitations; orphan limitations share the kind.
fn non_utf8_named(result: &LanguageDiffResult) -> Vec<&AnalysisLimitation> {
    of_kind(result, AnalysisLimitationKind::LanguageScopeUnsupported)
        .into_iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("not valid UTF-8"))
        })
        .collect()
}

fn of_kind(result: &LanguageDiffResult, kind: AnalysisLimitationKind) -> Vec<&AnalysisLimitation> {
    result
        .limitations
        .iter()
        .filter(|limitation| limitation.kind == kind)
        .collect()
}

/// The raw name is refused and named in a path-less limitation; a UTF-8 file
/// literally named `src/bad%FF.rs` keeps its own plain path, so the two never
/// share a `path` value.
// APFS refuses a file name that is not valid UTF-8 (EILSEQ, os error 92).
#[cfg(not(target_vendor = "apple"))]
#[test]
fn changed_rust_file_with_non_utf8_name_is_named_by_a_limitation() -> Result<(), String> {
    let fixture = Fixture::new("named")?;
    fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    fixture.write(&raw(b"src/bad\xff.rs"), DISCOUNT_SOURCE)?;
    // The literal-percent counterpart: a UTF-8 orphan spelled like the
    // escaped raw name.
    fixture.write(Path::new("src/bad%FF.rs"), DISCOUNT_SOURCE)?;
    let diff_text = format!(
        "{}{}{}",
        predicate_change("a/src/used.rs", "b/src/used.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\""),
        predicate_change("a/src/bad%FF.rs", "b/src/bad%FF.rs")
    );
    let (changed, result) = analyze(&fixture, &diff_text)?;
    // Fixture construction: the C-quoted header decodes to the raw bytes,
    // not lossy text, the literal name stays literal, and every file carries
    // the predicate edit.
    let parsed = changed
        .iter()
        .map(|file| file.path.as_os_str().as_bytes().to_vec())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        parsed,
        [
            b"src/bad%FF.rs".to_vec(),
            b"src/bad\xff.rs".to_vec(),
            b"src/used.rs".to_vec()
        ]
        .into_iter()
        .collect()
    );
    assert!(changed.iter().all(|file| file.added_lines.len() == 1));

    let files = finding_files(&fixture, &result);
    assert!(
        files.iter().any(|file| file == b"src/used.rs"),
        "the UTF-8 control must still seed findings"
    );
    assert!(
        files.iter().all(|file| file != b"src/bad\xff.rs"),
        "the non-UTF-8 file must seed no finding: {files:?}"
    );
    let named = non_utf8_named(&result);
    assert_eq!(named.len(), 1, "{:?}", result.limitations);
    let limitation = named[0];
    assert_eq!(limitation.path, None, "{limitation:?}");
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
    // The literal-percent file owns its plain path: exactly one limitation
    // claims it, its own orphan record, and the UTF-8 control earns none.
    let literal = result
        .limitations
        .iter()
        .filter(|limitation| limitation.path.as_deref() == Some("src/bad%FF.rs"))
        .collect::<Vec<_>>();
    assert_eq!(literal.len(), 1, "{:?}", result.limitations);
    assert!(
        literal[0]
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("module tree")),
        "{:?}",
        literal[0]
    );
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

/// A non-UTF-8 changed file absent from the worktree (deleted or not checked
/// out) gets one absent-file limitation by its escaped name and no "rename the
/// file" advice.
#[test]
fn absent_non_utf8_changed_file_keeps_only_the_absent_limitation() -> Result<(), String> {
    let fixture = Fixture::new("absent")?;
    fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    // Fixture construction: the non-UTF-8 file is in the diff but not on disk.
    assert!(!fixture.0.join(raw(b"src/bad\xff.rs")).exists());
    let diff_text = format!(
        "{}{}",
        predicate_change("a/src/used.rs", "b/src/used.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\"")
    );
    let (changed, result) = analyze(&fixture, &diff_text)?;
    assert!(
        changed
            .iter()
            .any(|file| file.path.as_os_str().as_bytes() == b"src/bad\xff.rs")
    );

    assert!(
        non_utf8_named(&result).is_empty(),
        "{:?}",
        result.limitations
    );
    let absent = of_kind(
        &result,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
    );
    assert_eq!(absent.len(), 1, "{:?}", result.limitations);
    assert_eq!(absent[0].path, None, "{:?}", absent[0]);
    assert!(
        absent[0].recovery.detail.contains("src/bad%FF.rs"),
        "{:?}",
        absent[0]
    );
    Ok(())
}

/// Two present raw names (bytes FF and FE) plus an absent UTF-8 name with a
/// literal U+FFFD at the same position: all three share one lossy spelling.
/// Each raw file is still named by its own limitation, and the absent UTF-8
/// file keeps its own absent-file disclosure.
// APFS refuses a file name that is not valid UTF-8 (EILSEQ, os error 92).
#[cfg(not(target_vendor = "apple"))]
#[test]
fn colliding_lossy_spellings_keep_each_raw_file_named() -> Result<(), String> {
    let fixture = Fixture::new("collide")?;
    fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    fixture.write(&raw(b"src/bad\xff.rs"), DISCOUNT_SOURCE)?;
    fixture.write(&raw(b"src/bad\xfe.rs"), DISCOUNT_SOURCE)?;
    // Fixture construction: the U+FFFD file is in the diff but not on disk,
    // and the two raw names are distinct present files.
    assert!(!fixture.0.join("src/bad\u{FFFD}.rs").exists());
    assert!(fixture.0.join(raw(b"src/bad\xff.rs")).is_file());
    assert!(fixture.0.join(raw(b"src/bad\xfe.rs")).is_file());
    let diff_text = format!(
        "{}{}{}{}",
        predicate_change("a/src/used.rs", "b/src/used.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\""),
        predicate_change("\"a/src/bad\\376.rs\"", "\"b/src/bad\\376.rs\""),
        predicate_change("a/src/bad\u{FFFD}.rs", "b/src/bad\u{FFFD}.rs")
    );
    let (changed, result) = analyze(&fixture, &diff_text)?;
    let parsed = changed
        .iter()
        .map(|file| file.path.as_os_str().as_bytes().to_vec())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        parsed,
        [
            b"src/bad\xfe.rs".to_vec(),
            b"src/bad\xff.rs".to_vec(),
            "src/bad\u{FFFD}.rs".as_bytes().to_vec(),
            b"src/used.rs".to_vec()
        ]
        .into_iter()
        .collect()
    );

    let named = non_utf8_named(&result);
    assert_eq!(named.len(), 2, "{:?}", result.limitations);
    for escaped in ["src/bad%FF.rs", "src/bad%FE.rs"] {
        assert_eq!(
            named
                .iter()
                .filter(|limitation| limitation.recovery.detail.contains(escaped))
                .count(),
            1,
            "{escaped}: {named:?}"
        );
    }
    let absent = of_kind(
        &result,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
    );
    assert_eq!(absent.len(), 1, "{:?}", result.limitations);
    assert_eq!(absent[0].path.as_deref(), Some("src/bad\u{FFFD}.rs"));
    // The absent UTF-8 file keeps only that record: the raw siblings' lossy
    // orphan key must not also name it.
    assert_eq!(
        result
            .limitations
            .iter()
            .filter(|limitation| limitation.path.as_deref() == Some("src/bad\u{FFFD}.rs"))
            .count(),
        1,
        "{:?}",
        result.limitations
    );
    Ok(())
}

/// The reverse collision: an absent raw name must not withhold the probes of
/// a present UTF-8 sibling whose name carries a literal U+FFFD.
#[test]
fn absent_raw_name_does_not_withhold_a_present_lossy_twin() -> Result<(), String> {
    let fixture = Fixture::new("twin")?;
    fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
    fixture.write(
        Path::new("src/lib.rs"),
        "#[path = \"bad\u{FFFD}.rs\"]\npub mod twin;\n",
    )?;
    fixture.write(Path::new("src/bad\u{FFFD}.rs"), DISCOUNT_SOURCE)?;
    assert!(!fixture.0.join(raw(b"src/bad\xff.rs")).exists());
    let diff_text = format!(
        "{}{}",
        predicate_change("a/src/bad\u{FFFD}.rs", "b/src/bad\u{FFFD}.rs"),
        predicate_change("\"a/src/bad\\377.rs\"", "\"b/src/bad\\377.rs\"")
    );
    let (_changed, result) = analyze(&fixture, &diff_text)?;

    let files = finding_files(&fixture, &result);
    assert!(
        files
            .iter()
            .any(|file| file.as_slice() == "src/bad\u{FFFD}.rs".as_bytes()),
        "the present UTF-8 twin must seed findings: {files:?} {:?}",
        result.limitations
    );
    let absent = of_kind(
        &result,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
    );
    assert_eq!(absent.len(), 1, "{:?}", result.limitations);
    assert_eq!(absent[0].path, None, "{:?}", absent[0]);
    assert!(absent[0].recovery.detail.contains("src/bad%FF.rs"));
    Ok(())
}

/// A long raw name still yields a recovery inside the contract cap: the whole
/// message is bounded, and the cut name carries a digest of its raw bytes.
// APFS refuses a file name that is not valid UTF-8 (EILSEQ, os error 92).
#[cfg(not(target_vendor = "apple"))]
#[test]
fn long_non_utf8_name_keeps_the_recovery_inside_the_contract_cap() -> Result<(), String> {
    // 159 is the reported overflow shape; three 120-character directory
    // levels force a cut (one component stays under the OS name limit).
    let deep = ["x".repeat(120), "x".repeat(120), "x".repeat(120)].join("/");
    for body in ["x".repeat(159), deep] {
        let fixture = Fixture::new(&format!("long{}", body.len()))?;
        fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
        fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
        fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
        if let Some((dirs, _)) = body.rsplit_once('/') {
            fs::create_dir_all(fixture.0.join("src").join(dirs))
                .map_err(|error| error.to_string())?;
        }
        let mut name = format!("src/{body}").into_bytes();
        name.extend_from_slice(b"\xff.rs");
        fixture.write(&raw(&name), DISCOUNT_SOURCE)?;
        let quoted = format!("src/{body}\\377.rs");
        let diff_text = format!(
            "{}{}",
            predicate_change("a/src/used.rs", "b/src/used.rs"),
            predicate_change(&format!("\"a/{quoted}\""), &format!("\"b/{quoted}\""))
        );
        let (changed, result) = analyze(&fixture, &diff_text)?;
        assert!(
            changed
                .iter()
                .any(|file| file.path.as_os_str().as_bytes() == name.as_slice())
        );

        let named = non_utf8_named(&result);
        assert_eq!(named.len(), 1, "{body}: {:?}", result.limitations);
        let recovery = &named[0].recovery.detail;
        assert!(
            recovery.chars().count()
                <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
            "{body}: {} chars: {recovery}",
            recovery.chars().count()
        );
        assert!(recovery.contains("src/xxxx"), "{recovery}");
        // A name that fits is shown whole; a cut one carries its digest.
        let whole = format!("src/{body}%FF.rs");
        if !body.contains('/') {
            assert!(recovery.contains(&whole), "{recovery}");
        } else {
            assert!(!recovery.contains(&whole), "{recovery}");
            assert!(recovery.contains("[name sha256 "), "{recovery}");
        }
    }
    Ok(())
}

/// Two absent raw names whose escaped spellings would otherwise read alike
/// (a literal backslash against a separator, and two long names differing
/// only past the cut) stay two distinct records.
#[test]
fn distinct_raw_names_keep_distinct_disclosures() -> Result<(), String> {
    let fixture = Fixture::new("distinct")?;
    fixture.write(Path::new("Cargo.toml"), CARGO_TOML)?;
    fixture.write(Path::new("src/lib.rs"), "pub mod used;\n")?;
    fixture.write(Path::new("src/used.rs"), DISCOUNT_SOURCE)?;
    let long = "y".repeat(400);
    let quoted = [
        "src/a\\\\b\\377.rs".to_string(),
        "src/a/b\\377.rs".to_string(),
        format!("src/{long}1\\377.rs"),
        format!("src/{long}2\\377.rs"),
    ];
    let mut diff_text = predicate_change("a/src/used.rs", "b/src/used.rs");
    for path in &quoted {
        diff_text.push_str(&predicate_change(
            &format!("\"a/{path}\""),
            &format!("\"b/{path}\""),
        ));
    }
    let (changed, result) = analyze(&fixture, &diff_text)?;
    // Fixture construction: the backslash stays a literal byte, so the first
    // two names are distinct raw paths, and none of the four is on disk.
    let raw_names = changed
        .iter()
        .map(|file| file.path.as_os_str().as_bytes().to_vec())
        .filter(|bytes| bytes.contains(&0xff))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(raw_names.len(), 4, "{raw_names:?}");
    assert!(raw_names.contains(b"src/a\\b\xff.rs".as_slice()));
    assert!(raw_names.contains(b"src/a/b\xff.rs".as_slice()));

    let absent = of_kind(
        &result,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
    );
    let recoveries = absent
        .iter()
        .map(|limitation| limitation.recovery.detail.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(absent.len(), 4, "{:?}", result.limitations);
    assert_eq!(recoveries.len(), 4, "{recoveries:?}");
    assert!(
        recoveries
            .iter()
            .any(|text| text.contains("src/a%5Cb%FF.rs"))
    );
    assert!(recoveries.iter().any(|text| text.contains("src/a/b%FF.rs")));
    assert!(recoveries.iter().all(|text| text.chars().count()
        <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS));
    Ok(())
}

/// Under a crate subroot the diff names repository-relative paths; presence
/// of a raw name is decided by its raw components, never by its U+FFFD twin,
/// in both directions.
// APFS refuses a file name that is not valid UTF-8 (EILSEQ, os error 92).
#[cfg(not(target_vendor = "apple"))]
#[test]
fn crate_subroot_presence_uses_the_raw_name() -> Result<(), String> {
    for raw_present in [true, false] {
        let fixture = Fixture::new(if raw_present { "sub-raw" } else { "sub-twin" })?;
        let crate_root = fixture.0.join("crates/shop");
        fs::create_dir_all(crate_root.join("src")).map_err(|error| error.to_string())?;
        fixture.write(Path::new("crates/shop/Cargo.toml"), CARGO_TOML)?;
        fixture.write(Path::new("crates/shop/src/lib.rs"), "pub mod used;\n")?;
        fixture.write(Path::new("crates/shop/src/used.rs"), DISCOUNT_SOURCE)?;
        let present = if raw_present {
            raw(b"crates/shop/src/bad\xff.rs")
        } else {
            PathBuf::from("crates/shop/src/bad\u{FFFD}.rs")
        };
        fixture.write(&present, DISCOUNT_SOURCE)?;
        assert_eq!(
            fixture.0.join(raw(b"crates/shop/src/bad\xff.rs")).is_file(),
            raw_present
        );
        let diff_text = format!(
            "{}{}",
            predicate_change("a/crates/shop/src/used.rs", "b/crates/shop/src/used.rs"),
            predicate_change(
                "\"a/crates/shop/src/bad\\377.rs\"",
                "\"b/crates/shop/src/bad\\377.rs\""
            )
        );
        let changed = diff::parse_unified_diff(&diff_text);
        let result = RustAdapter.analyze_diff(
            &draft_options(&crate_root),
            &OraclePolicy::default(),
            &changed,
        )?;

        let named = non_utf8_named(&result);
        let absent = of_kind(
            &result,
            AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
        );
        if raw_present {
            assert_eq!(named.len(), 1, "{:?}", result.limitations);
            assert!(absent.is_empty(), "{:?}", result.limitations);
        } else {
            assert!(named.is_empty(), "{:?}", result.limitations);
            assert_eq!(absent.len(), 1, "{:?}", result.limitations);
            assert!(absent[0].recovery.detail.contains("bad%FF.rs"));
        }
    }
    Ok(())
}
