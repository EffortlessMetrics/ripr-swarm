#![cfg(not(ripr_lib_test_skip = "analysis::tests"))]
use super::*;
use std::fs;

#[test]
fn stable_path_text_escapes_reserved_percent_on_every_platform() {
    assert_eq!(
        stable_path_text(Path::new("pricing_%FF.rs")),
        "pricing_%25FF.rs"
    );
    assert_ne!(
        stable_path_text(Path::new("pricing_%FF.rs")),
        "pricing_%FF.rs"
    );
}

#[cfg(unix)]
#[test]
fn stable_source_path_text_preserves_literal_backslashes_before_display() {
    for (native, encoded) in [
        ("src/odd\\receipt.rs", "src/odd%5Creceipt.rs"),
        ("src/odd/receipt.rs", "src/odd/receipt.rs"),
        ("src/odd%5Creceipt.rs", "src/odd%255Creceipt.rs"),
    ] {
        assert_eq!(stable_source_path_text(Path::new(native)), encoded);
        assert_eq!(decode_stable_path_text(encoded), PathBuf::from(native));
    }
    assert_ne!(
        stable_source_path_text(Path::new(r"src/odd\receipt.rs")),
        stable_source_path_text(Path::new("src/odd/receipt.rs"))
    );
    // #15908: the identity encoder is the same lossless encoder, so a
    // finding in `src/odd\receipt.rs` never borrows the path and gap id
    // of `src/odd/receipt.rs`.
    assert_eq!(
        stable_path_text(Path::new(r"src/odd\receipt.rs")),
        "src/odd%5Creceipt.rs"
    );
    assert_ne!(
        stable_path_text(Path::new(r"src/odd\receipt.rs")),
        stable_path_text(Path::new("src/odd/receipt.rs"))
    );
}

#[cfg(windows)]
#[test]
fn stable_source_path_text_normalizes_native_separators_on_windows() {
    assert_eq!(
        stable_source_path_text(Path::new(r"tests\receipt.rs")),
        "tests/receipt.rs"
    );
}

/// The decoder inverts the encoder's `%` layer on every platform: a
/// literal `%` round-trips, while lowercase hex and stray `%` — spellings
/// the encoder never emits — stay literal instead of manufacturing bytes
/// (#6874).
#[test]
fn decode_stable_path_text_inverts_the_encoder_percent_layer() {
    assert_eq!(
        decode_stable_path_text("pricing_%25FF.rs"),
        PathBuf::from("pricing_%FF.rs")
    );
    assert_eq!(
        decode_stable_path_text(&stable_path_text(Path::new("100% sure.rs"))),
        PathBuf::from("100% sure.rs")
    );
    // Not URI decoding: only the encoder's own uppercase spellings decode.
    assert_eq!(decode_stable_path_text("a%2fb"), PathBuf::from("a%2fb"));
    assert_eq!(
        decode_stable_path_text("100% sure.rs"),
        PathBuf::from("100% sure.rs")
    );
    assert_eq!(decode_stable_path_text("%"), PathBuf::from("%"));
}

/// Non-UTF-8 bytes round-trip exactly, and the literal-`%` name never
/// merges with the invalid-byte name it resembles (#6874).
#[cfg(unix)]
#[test]
fn decode_stable_path_text_keeps_invalid_bytes_distinct() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let invalid = PathBuf::from(OsString::from_vec(b"pricing_\xff.rs".to_vec()));
    assert_eq!(stable_path_text(&invalid), "pricing_%FF.rs");
    assert_eq!(decode_stable_path_text("pricing_%FF.rs"), invalid);
    assert_ne!(
        decode_stable_path_text("pricing_%25FF.rs"),
        decode_stable_path_text("pricing_%FF.rs")
    );
}

fn path_text_config() -> proptest::test_runner::Config {
    proptest::test_runner::Config {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(256),
        failure_persistence: None,
        ..proptest::test_runner::Config::default()
    }
}

#[cfg(unix)]
fn native_path(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

/// #13949: every `%` the encoder emits starts a `%XX` spelling with
/// uppercase hex, the only spelling the decoder reads back.
fn percent_spellings_are_canonical(encoded: &str) -> bool {
    let upper_hex = |byte: &u8| matches!(byte, b'0'..=b'9' | b'A'..=b'F');
    let bytes = encoded.as_bytes();
    bytes.iter().enumerate().all(|(at, byte)| {
        *byte != b'%'
            || matches!(
                bytes.get(at + 1..at + 3),
                Some([high, low]) if upper_hex(high) && upper_hex(low)
            )
    })
}

/// A small alphabet that keeps the percent layer's hazards in play: `%`,
/// hex digits of both cases, separators, a backslash, invalid and
/// multi-byte UTF-8 lead bytes, and plain text.
#[cfg(unix)]
fn hazard_bytes() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
    proptest::collection::vec(
        proptest::sample::select(vec![
            b'%', b'5', b'C', b'2', b'A', b'F', b'f', b'c', b'8', b'0', b'\\', b'/', b'a', 0x80,
            0xC3, 0xA9, 0xFF,
        ]),
        0..16,
    )
}

proptest::proptest! {
    #![proptest_config(path_text_config())]

    /// #13949: the display form round-trips every path without a
    /// backslash (which display normalization folds into `/` by design,
    /// see `stable_source_path_text_preserves_literal_backslashes_before_display`),
    /// whatever percent signs, hex digits, spaces or non-ASCII text it
    /// carries. The comparison is on the exact OS string, so a decoder
    /// that normalized repeated or trailing separators would fail.
    #[test]
    fn proptest_stable_path_text_round_trips_paths_without_backslashes(
        text in "[%0-9A-Fa-f/ a-z\u{e9}]{0,24}"
    ) {
        let path = PathBuf::from(&text);
        let encoded = stable_path_text(&path);
        proptest::prop_assert!(percent_spellings_are_canonical(&encoded));
        let decoded = decode_stable_path_text(&encoded);
        proptest::prop_assert_eq!(decoded.as_os_str(), path.as_os_str());
    }
}

#[cfg(unix)]
proptest::proptest! {
    #![proptest_config(path_text_config())]

    /// #13949: on Unix the source-identity encoding round-trips native
    /// bytes exactly over a small hazard alphabet (see `hazard_bytes`):
    /// invalid UTF-8, valid multi-byte sequences, backslashes and literal
    /// `%XX` spellings that resemble the encoder's own escapes. It does
    /// not sample the whole byte range.
    #[test]
    fn proptest_stable_source_path_text_round_trips_hazard_bytes(
        bytes in hazard_bytes()
    ) {
        let path = native_path(bytes);
        let encoded = stable_source_path_text(&path);
        proptest::prop_assert!(percent_spellings_are_canonical(&encoded));
        let decoded = decode_stable_path_text(&encoded);
        proptest::prop_assert_eq!(decoded.as_os_str(), path.as_os_str());
    }

    /// #13949: distinct native paths never share a source-identity
    /// spelling, so a literal `%80` or `%5C` cannot merge with an invalid
    /// byte or a backslash. The second path is a one-edit mutation of the
    /// first, so near-collisions are the common case.
    #[test]
    fn proptest_stable_source_path_text_is_injective(
        left in hazard_bytes(),
        edit in proptest::sample::select(vec![0u8, 1, 2]),
        at in 0usize..16,
        replacement in proptest::sample::select(vec![b'%', b'5', b'C', b'8', b'0', b'\\', 0x80, 0xFF]),
    ) {
        let mut right = left.clone();
        let at = at.min(right.len());
        match edit {
            0 if at < right.len() => right[at] = replacement,
            1 => right.insert(at, replacement),
            _ if at < right.len() => {
                right.remove(at);
            }
            _ => {}
        }
        proptest::prop_assume!(left != right);
        proptest::prop_assert_ne!(
            stable_source_path_text(&native_path(left)),
            stable_source_path_text(&native_path(right))
        );
    }
}

/// #5996: one finding, one location string. The verbatim-root MCP form
/// and the absolute-root LSP form must both render as the CLI's
/// workspace-relative shape, and an already-relative CLI location must
/// keep its exact bytes.
#[test]
fn finding_location_text_renders_one_shape_for_every_root_spelling() {
    let drive = "F:";
    // MCP: a verbatim absolute root joined into every finding location.
    let verbatim_root = PathBuf::from(format!(r"\\?\{drive}\repo"));
    let verbatim_file = verbatim_root.join("src").join("main.rs");
    assert_eq!(
        finding_location_text_with_platform(&verbatim_root, &verbatim_file, true),
        "./src/main.rs",
        "the verbatim //?/ prefix must never reach a rendered location"
    );
    // LSP: a plain absolute root, same file bytes as the CLI form.
    let absolute_root = PathBuf::from(format!(r"{drive}\repo"));
    let absolute_file = absolute_root.join("src").join("main.rs");
    assert_eq!(
        finding_location_text_with_platform(&absolute_root, &absolute_file, true),
        "./src/main.rs"
    );
    // CLI: the producer already joined the relative root; bytes stay.
    assert_eq!(
        finding_location_text_with_platform(Path::new("."), Path::new("./src/main.rs"), true),
        "./src/main.rs"
    );
    // Outside the root renders plain absolute; other verbatim forms stay.
    let outside = PathBuf::from(format!(r"{drive}\other\lib.rs"));
    assert_eq!(
        finding_location_text_with_platform(&absolute_root, &outside, true),
        format!("{drive}/other/lib.rs")
    );
    assert_eq!(
        finding_location_text_with_platform(
            &absolute_root,
            Path::new(r"\\?\UNC\server\share\x.rs"),
            true
        ),
        "//?/UNC/server/share/x.rs"
    );
    // Unix shapes are never verbatim-stripped: the prefix would be a
    // filename character there.
    assert_eq!(
        finding_location_text_with_platform(
            Path::new("/repo"),
            Path::new("/repo/src/main.rs"),
            false
        ),
        "./src/main.rs"
    );
    assert_eq!(
        finding_location_text_with_platform(
            Path::new("/repo"),
            Path::new(r"\\?\F:\repo\src\main.rs"),
            false
        ),
        // On Unix the backslashes are file-name bytes, spelled `%5C`
        // (#15908); a Windows host still reads them as separators.
        if cfg!(unix) {
            r"%5C%5C?%5CF:%5Crepo%5Csrc%5Cmain.rs"
        } else {
            r"//?/F:/repo/src/main.rs"
        }
    );
}

/// A `strip_prefix` remainder containing `..` resolves outside the root,
/// so it keeps the plain full spelling instead of serving a
/// workspace-joined `./..` escape on the wire (#6877).
#[test]
fn finding_location_text_rejects_a_parent_escape() {
    assert_eq!(
        finding_location_text_with_platform(
            Path::new("/repo"),
            Path::new("/repo/../outside.rs"),
            false
        ),
        "/repo/../outside.rs"
    );
    assert_eq!(
        finding_location_text_with_platform(
            Path::new("/repo"),
            Path::new("/repo/sub/../../outside.rs"),
            false
        ),
        "/repo/sub/../../outside.rs"
    );
    // The guard runs after the verbatim rewrite, so a verbatim drive
    // path with `..` falls back too. Same spelling on both hosts: where
    // the drive path does not parse, the strip already fails. Built via
    // `format!` like the sibling cases: a literal drive-absolute
    // path trips check-local-context.
    let drive = "F:";
    let verbatim_root = PathBuf::from(format!(r"\\?\{drive}\repo"));
    // Concatenated, not joined: `PathBuf::join("..")` would normalize
    // the escape away before the renderer sees it.
    let verbatim_escape = PathBuf::from(format!(r"\\?\{drive}\repo\..\outside.rs"));
    assert_eq!(
        finding_location_text_with_platform(&verbatim_root, &verbatim_escape, true),
        format!("{drive}/repo/../outside.rs")
    );
}

#[cfg(unix)]
#[test]
fn stable_path_text_keeps_invalid_byte_encoding_distinct_from_literal_escape() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let invalid = PathBuf::from(OsString::from_vec(b"pricing_\xff.rs".to_vec()));
    let literal = Path::new("pricing_%FF.rs");

    assert_eq!(stable_path_text(&invalid), "pricing_%FF.rs");
    assert_eq!(stable_path_text(literal), "pricing_%25FF.rs");
    assert_ne!(stable_path_text(&invalid), stable_path_text(literal));
}

/// Each rejection branch of the rerun-anchor guard, asserted by reason so a
/// single platform's `is_absolute()` behavior cannot mask an unexercised
/// branch.
///
/// These shapes are platform-independent: a leading separator yields
/// `RootDir` on both Windows and Unix, and `..` yields `ParentDir` on both.
#[cfg(feature = "lang-typescript")]
#[test]
fn scope_anchor_escape_reason_names_each_rejection_branch() {
    // Accepted: strictly root-relative anchors.
    for accepted in ["foo", "src/discount.ts", "./src/discount.ts", "a/b/c.tsx"] {
        assert_eq!(
            scope_anchor_escape_reason(Path::new(accepted)),
            None,
            "{accepted} is root-relative and must be accepted"
        );
    }

    assert_eq!(
        scope_anchor_escape_reason(Path::new("")),
        Some("empty anchor")
    );
    for traversal in ["../outside.ts", "src/../../outside.ts", ".."] {
        assert_eq!(
            scope_anchor_escape_reason(Path::new(traversal)),
            Some("parent traversal"),
            "{traversal} must be refused as traversal"
        );
    }
    // The regression this guard exists for: rooted but NOT absolute on
    // Windows. Only a *forward* slash is a separator on both platforms, so
    // only these shapes yield `RootDir` everywhere. Backslash-leading and
    // drive-prefixed shapes are Windows-only and are asserted separately.
    for rooted in ["/etc/hostname", "/foo", "/a/b/c.ts"] {
        assert_eq!(
            scope_anchor_escape_reason(Path::new(rooted)),
            Some("rooted path"),
            "{rooted} must be refused as rooted"
        );
    }
}

/// Backslash separators, drive letters, and UNC prefixes are Windows-only
/// path syntax, so these shapes can only be asserted there.
#[cfg(all(windows, feature = "lang-typescript"))]
#[test]
fn scope_anchor_escape_reason_refuses_windows_rooted_and_prefixed_paths() {
    // A backslash is a separator on Windows, yielding `RootDir`.
    assert_eq!(
        scope_anchor_escape_reason(Path::new(r"\foo")),
        Some("rooted path")
    );
    // `check-local-context` forbids drive-letter path literals in tracked
    // files, so the drive shapes are assembled from parts.
    let drive = "C:";
    for prefixed in [
        format!(r"{drive}\x"),
        r"\\srv\share\x".to_string(),
        format!(r"\\?\{drive}\x"),
    ] {
        assert_eq!(
            scope_anchor_escape_reason(Path::new(&prefixed)),
            Some("drive or UNC prefix"),
            "{prefixed} must be refused as a prefixed path"
        );
    }
}

/// On Unix neither a backslash nor a drive letter is path syntax, so both
/// are ordinary relative filenames and must be accepted rather than refused
/// by accident.
#[cfg(all(unix, feature = "lang-typescript"))]
#[test]
fn scope_anchor_escape_reason_treats_windows_syntax_as_unix_filenames() {
    // Assembled from parts: `check-local-context` forbids drive-letter
    // literals in tracked files.
    let drive = "C:";
    for filename in [r"\foo".to_string(), format!(r"{drive}\x")] {
        assert_eq!(
            scope_anchor_escape_reason(Path::new(&filename)),
            None,
            "{filename} is an ordinary Unix filename"
        );
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-{name}-{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn analyzes_simple_predicate_gap() -> Result<(), String> {
    let root = temp_dir("simple");
    fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("failed to create src directory: {error}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|error| format!("failed to create tests directory: {error}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| format!("failed to write Cargo.toml: {error}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn price(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#,
    )
    .map_err(|error| format!("failed to write src/lib.rs: {error}"))?;
    fs::write(
        root.join("tests/pricing.rs"),
        r#"
#[test]
fn premium_customer_gets_discount() {
    let total = x::price(10000, 100);
    assert!(total > 0);
}
"#,
    )
    .map_err(|error| format!("failed to write tests/pricing.rs: {error}"))?;
    fs::write(
        root.join("diff.patch"),
        r#"diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn price(amount: i32, threshold: i32) -> i32 {
+    if amount >= threshold { amount - 10 } else { amount }
 }
"#,
    )
    .map_err(|error| format!("failed to write diff.patch: {error}"))?;
    let out = run_analysis(&AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;
    assert!(!out.findings.is_empty());
    assert!(
        out.findings
            .iter()
            .any(|f| f.class == crate::domain::ExposureClass::WeaklyExposed
                || f.class == crate::domain::ExposureClass::InfectionUnknown)
    );

    let instant = run_analysis(&AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: AnalysisMode::Instant,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;
    assert!(instant.findings.iter().any(|finding| {
        finding.class == crate::domain::ExposureClass::StaticUnknown
            && finding.ripr.reach.state == crate::domain::StageState::Unknown
            && finding
                .stop_reasons
                .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
            && finding.static_limit_kind
                == Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved)
            && finding
                .evidence
                .iter()
                .any(|line| line.contains("partial_index_reach:"))
    }));
    Ok(())
}

/// #5316: the common Rust layout keeps tests in an inline `#[cfg(test)]`
/// module of an ordinary source file. Instant mode leaves that unchanged file
/// out of the index, so a definite `no_static_path` would claim a search that
/// never ran there. The control file without test attributes keeps no-path.
fn instant_reach_with_unchanged_sibling(
    name: &str,
    sibling: &str,
) -> Result<Vec<crate::domain::Finding>, String> {
    let root = temp_dir(name);
    fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("failed to create src directory: {error}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| format!("failed to write Cargo.toml: {error}"))?;
    fs::write(
        root.join("src/lib.rs"),
        "pub mod pricing;\npub mod checkout;\n",
    )
    .map_err(|error| format!("failed to write src/lib.rs: {error}"))?;
    fs::write(
        root.join("src/pricing.rs"),
        "pub fn price(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n",
    )
    .map_err(|error| format!("failed to write src/pricing.rs: {error}"))?;
    fs::write(root.join("src/checkout.rs"), sibling)
        .map_err(|error| format!("failed to write src/checkout.rs: {error}"))?;
    fs::write(
        root.join("diff.patch"),
        r#"diff --git a/src/pricing.rs b/src/pricing.rs
index 0000000..1111111 100644
--- a/src/pricing.rs
+++ b/src/pricing.rs
@@ -1,3 +1,3 @@
 pub fn price(amount: i32, threshold: i32) -> i32 {
+    if amount >= threshold { amount - 10 } else { amount }
 }
"#,
    )
    .map_err(|error| format!("failed to write diff.patch: {error}"))?;
    let out = run_analysis(&AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: AnalysisMode::Instant,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;
    let _ = fs::remove_dir_all(&root);
    Ok(out.findings)
}

#[test]
fn instant_mode_abstains_when_an_unindexed_source_file_holds_inline_tests() -> Result<(), String> {
    let inline = instant_reach_with_unchanged_sibling(
        "instant-inline-tests",
        "pub fn total() -> i32 { crate::pricing::price(10000, 100) }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn total_is_positive() {\n        assert!(crate::pricing::price(10000, 100) > 0);\n    }\n}\n",
    )?;
    assert!(
        !inline.is_empty(),
        "the changed predicate must produce a finding"
    );
    assert!(
        inline
            .iter()
            .all(|finding| finding.class != crate::domain::ExposureClass::NoStaticPath),
        "an unsearched inline test module must not leave a definite no-path: {inline:?}"
    );
    assert!(inline.iter().any(|finding| {
        finding.class == crate::domain::ExposureClass::StaticUnknown
            && finding
                .evidence
                .iter()
                .any(|line| line.starts_with("partial_index_reach:"))
    }));

    let control = instant_reach_with_unchanged_sibling(
        "instant-no-inline-tests",
        "pub fn total() -> i32 { crate::pricing::price(10000, 100) }\n",
    )?;
    assert!(
        control.iter().any(|finding| {
            finding.class == crate::domain::ExposureClass::NoStaticPath
                && !finding
                    .evidence
                    .iter()
                    .any(|line| line.starts_with("partial_index_reach:"))
        }),
        "a workspace with no test anywhere keeps its no-path reading: {control:?}"
    );
    Ok(())
}

#[test]
fn repo_analysis_finds_predicate_in_production_file() -> Result<(), String> {
    let root = temp_dir("repo_pred");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|e| format!("failed to create tests dir: {e}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|e| format!("failed to write Cargo.toml: {e}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn price(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#,
    )
    .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    fs::write(
        root.join("tests/pricing.rs"),
        r#"
#[test]
fn premium_customer_gets_discount() {
    let total = x::price(10000, 100);
    assert!(total > 0);
}
"#,
    )
    .map_err(|e| format!("failed to write tests/pricing.rs: {e}"))?;

    let out = run_repo_analysis(&AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;

    if out.findings.is_empty() {
        return Err("expected at least one finding from repo analysis".to_string());
    }
    if !out
        .findings
        .iter()
        .any(|f| f.probe.family == crate::domain::ProbeFamily::Predicate)
    {
        return Err("expected at least one Predicate family finding".to_string());
    }
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn typescript_repo_readiness_uses_preview_file_scope() -> Result<(), String> {
    let root = temp_dir("ts_readiness_scope");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::create_dir_all(root.join("fixtures/noise/src"))
        .map_err(|e| format!("failed to create ignored fixture dir: {e}"))?;
    fs::write(
        root.join("package.json"),
        r#"{"devDependencies":{"vitest":"^1.0.0"}}"#,
    )
    .map_err(|e| format!("failed to write package.json: {e}"))?;
    fs::write(root.join("pnpm-lock.yaml"), "")
        .map_err(|e| format!("failed to write pnpm-lock.yaml: {e}"))?;
    fs::write(root.join("src/app.ts"), "export const value = 1;\n")
        .map_err(|e| format!("failed to write source file: {e}"))?;
    fs::write(
        root.join("src/app.test.ts"),
        "import { value } from './app';\n",
    )
    .map_err(|e| format!("failed to write test file: {e}"))?;
    fs::write(
        root.join("fixtures/noise/src/noise.test.ts"),
        "test('noise', () => {});\n",
    )
    .map_err(|e| format!("failed to write ignored fixture test file: {e}"))?;

    let readiness = workspace_typescript_repo_readiness(&root)
        .ok_or_else(|| "expected TypeScript readiness card".to_string())?;

    assert_eq!(readiness.source_file_count, 1);
    assert_eq!(readiness.test_file_count, 1);
    assert_eq!(readiness.verify_command_count, 1);
    assert_eq!(readiness.runner_status, "resolved");

    fs::remove_dir_all(&root).map_err(|e| format!("failed to remove temp dir: {e}"))?;
    Ok(())
}

#[test]
fn owner_symbols_for_lines_names_containing_function() -> Result<(), String> {
    let root = temp_dir("owner_lines");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    let discount = 10;
    if amount >= threshold {
        amount - discount
    } else {
        amount
    }
}

pub fn unrelated() -> i32 {
    0
}
"#,
    )
    .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;

    let owners = owner_symbols_for_lines(
        &root,
        &[
            (PathBuf::from("src/lib.rs"), 3),
            (PathBuf::from("src/lib.rs"), 11),
        ],
    )?;

    if !owners
        .iter()
        .any(|owner| owner.line == 3 && owner.owner.ends_with("discounted_total"))
    {
        return Err(format!("expected discounted_total owner, got {owners:?}"));
    }
    if !owners
        .iter()
        .any(|owner| owner.line == 11 && owner.owner.ends_with("unrelated"))
    {
        return Err(format!("expected unrelated owner, got {owners:?}"));
    }
    Ok(())
}

#[test]
fn edited_headers_name_a_test_whose_attribute_line_was_added() -> Result<(), String> {
    // #12940 review (Devin): adding `#[test]` above an existing function
    // edits that test although its indexed span starts at `fn`. An
    // attribute above a different, untouched test stays unattributed.
    let root = temp_dir("edited_attribute_headers");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    let source = "pub fn one() -> i32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    // registers the check\n    fn checks_one() {\n        assert_eq!(one(), 1);\n    }\n\n    #[test]\n    fn neighbor() {\n        assert_eq!(one(), 1);\n    }\n}\n";
    fs::write(root.join("src/lib.rs"), source)
        .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    // Line 9 is the added `#[test]`; `fn checks_one` is on line 11.
    let ownership = changed_line_ownership_for_lines(&root, &[(PathBuf::from("src/lib.rs"), 9)]);
    fs::remove_dir_all(&root).map_err(|e| format!("failed to remove temp dir: {e}"))?;
    let ownership = ownership?;
    assert_eq!(
        ownership.edited_function_headers,
        vec![(PathBuf::from("src/lib.rs"), 11)],
        "only the test under the added attribute is edited"
    );
    Ok(())
}

fn edited_headers_for(
    label: &str,
    source: &str,
    line: usize,
) -> Result<Vec<(PathBuf, usize)>, String> {
    let root = temp_dir(label);
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::write(root.join("src/lib.rs"), source)
        .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    let ownership = changed_line_ownership_for_lines(&root, &[(PathBuf::from("src/lib.rs"), line)]);
    fs::remove_dir_all(&root).map_err(|e| format!("failed to remove temp dir: {e}"))?;
    Ok(ownership?.edited_function_headers)
}

const MULTILINE_ATTRIBUTE_TESTS: &str = "pub fn one() -> i32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[cfg(all(\n        unix,\n        feature = \"x\"\n    ))] // gated\n    #[test]\n    fn gated() {\n        assert_eq!(one(), 1);\n    }\n\n    #[test]\n    fn neighbor() {\n        assert_eq!(one(), 1);\n    }\n}\n";

#[test]
fn edited_headers_name_a_test_whose_multiline_attribute_argument_changed() -> Result<(), String> {
    // #12940 review: editing only `feature = "x"` inside a multi-line
    // `#[cfg(all(...))]` above `#[test] fn gated` (line 14) edits that
    // test; the untouched neighbor (line 19) stays unattributed.
    for line in [9, 11, 12, 13] {
        let headers = edited_headers_for(
            "edited_multiline_attribute",
            MULTILINE_ATTRIBUTE_TESTS,
            line,
        )?;
        assert_eq!(
            headers,
            vec![(PathBuf::from("src/lib.rs"), 14)],
            "line {line} of the attribute prefix edits only `gated`"
        );
    }
    Ok(())
}

#[test]
fn edited_headers_follow_an_attribute_prefix_longer_than_sixteen_lines() -> Result<(), String> {
    let mut source = String::from("pub fn one() -> i32 {\n    1\n}\n\n");
    // Lines 5..=24: twenty attribute lines, then `#[test]` on 25 and the
    // `fn` token on 26.
    for index in 0..20 {
        source.push_str(&format!("#[doc = \"line {index}\"]\n"));
    }
    source.push_str("#[test]\nfn long_prefix() {\n    assert_eq!(one(), 1);\n}\n");
    let headers = edited_headers_for("edited_long_attribute_prefix", &source, 5)?;
    assert_eq!(headers, vec![(PathBuf::from("src/lib.rs"), 26)]);
    Ok(())
}

#[test]
fn edited_headers_credit_every_test_when_the_attribute_cannot_be_placed() -> Result<(), String> {
    // An edited, unbalanced `]]` (line 10) above `#[test] fn second`
    // (line 12) cannot be matched to an opener, so the edit stays
    // "possibly any test in this file" instead of "none".
    let source = "pub fn one() -> i32 {\n    1\n}\n\n#[test]\nfn first() {\n    assert_eq!(one(), 1);\n}\n\n]]\n#[test]\nfn second() {\n    assert_eq!(one(), 1);\n}\n";
    let headers = edited_headers_for("edited_unplaceable_attribute", source, 10)?;
    assert_eq!(
        headers,
        vec![
            (PathBuf::from("src/lib.rs"), 6),
            (PathBuf::from("src/lib.rs"), 12)
        ]
    );
    Ok(())
}

#[test]
fn edited_headers_ignore_brackets_in_strings_and_cross_block_comments() -> Result<(), String> {
    // #12940 review: an unbalanced `[` inside a string or a trailing
    // comment must not close a multi-line attribute early, and a block
    // comment sits in the prefix like a line comment.
    let source = "pub fn one() -> i32 {\n    1\n}\n\n#[cfg_attr(\n    feature = \"x\", // see [1\n    doc = \"see [docs\"\n)]\n#[test]\n/* reason */\nfn t() {\n    assert_eq!(one(), 1);\n}\n";
    // `fn t` is on line 11.
    for line in [5, 6, 7, 8, 9, 10] {
        let headers = edited_headers_for("edited_string_bracket_attribute", source, line)?;
        assert_eq!(
            headers,
            vec![(PathBuf::from("src/lib.rs"), 11)],
            "line {line} of the prefix edits `t`"
        );
    }
    Ok(())
}

#[test]
fn edited_headers_credit_every_test_across_a_raw_string_attribute() -> Result<(), String> {
    // A raw string can hold `"` and `[`, which a line scan cannot place,
    // so an edit in its prefix stays "possibly any test in this file".
    let source = "#[test]\nfn first() {\n    assert!(true);\n}\n\n#[doc = r#\"a \" [ b\"#]\n#[test]\nfn second() {\n    assert!(true);\n}\n";
    let headers = edited_headers_for("edited_raw_string_attribute", source, 6)?;
    assert_eq!(
        headers,
        vec![
            (PathBuf::from("src/lib.rs"), 2),
            (PathBuf::from("src/lib.rs"), 8)
        ]
    );
    Ok(())
}

#[test]
fn edited_headers_credit_every_test_for_a_module_gate_edit() -> Result<(), String> {
    // Editing `#[cfg(test)]` above `mod tests {` can gate every test in
    // it, so the edit is not placed on one test.
    let source = "pub fn one() -> i32 {\n    1\n}\n\n#[cfg(all(test, feature = \"slow\"))]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn a() {\n        assert_eq!(one(), 1);\n    }\n\n    #[test]\n    fn b() {\n        assert_eq!(one(), 1);\n    }\n}\n";
    let headers = edited_headers_for("edited_module_gate", source, 5)?;
    assert_eq!(
        headers,
        vec![
            (PathBuf::from("src/lib.rs"), 10),
            (PathBuf::from("src/lib.rs"), 15)
        ]
    );
    Ok(())
}

#[test]
fn edited_headers_do_not_credit_a_test_below_module_code() -> Result<(), String> {
    // A changed `const` above `#[test] fn` is module code, not the test's
    // attribute prefix.
    let source =
        "pub const LIMIT: usize = 3;\n#[test]\nfn below() {\n    assert_eq!(LIMIT, 3);\n}\n";
    let headers = edited_headers_for("edited_module_code_above_test", source, 1)?;
    assert!(headers.is_empty(), "module code edits no test: {headers:?}");
    Ok(())
}

#[test]
fn edited_headers_name_a_macro_generated_test_edited_past_its_header() -> Result<(), String> {
    // #12940 review: a `macro_rules!` test has no function fact; it is
    // pinned to its invocation span, so an edit deep inside that span
    // must still mark it edited (by the invocation's start line).
    let root = temp_dir("edited_macro_test_headers");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    let source = "pub fn one() -> i32 {\n    1\n}\n\nmacro_rules! suite {\n    ($($t:tt)*) => { $($t)* };\n}\n\nsuite! {\n    #[test]\n    fn made() {\n        let v0 = 0;\n        let v1 = 1;\n        let v2 = 2;\n        let v3 = 3;\n        let v4 = 4;\n        let v5 = 5;\n        let v6 = 6;\n        let v7 = 7;\n        let v8 = 8;\n        let v9 = 9;\n        let v10 = 10;\n        let v11 = 11;\n        let v12 = 12;\n        let v13 = 13;\n        assert_eq!(one(), 1);\n    }\n}\n".to_string();
    fs::write(root.join("src/lib.rs"), &source)
        .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    // Line 9 is `suite! {`; line 25 is past the 12-line window.
    let ownership = changed_line_ownership_for_lines(&root, &[(PathBuf::from("src/lib.rs"), 25)]);
    fs::remove_dir_all(&root).map_err(|e| format!("failed to remove temp dir: {e}"))?;
    let ownership = ownership?;
    assert!(
        ownership
            .edited_function_headers
            .contains(&(PathBuf::from("src/lib.rs"), 9)),
        "macro test edited past its header must be named: {:?}",
        ownership.edited_function_headers
    );
    assert!(
        !ownership
            .edited_function_headers
            .contains(&(PathBuf::from("src/lib.rs"), 1)),
        "an untouched function is not edited: {:?}",
        ownership.edited_function_headers
    );
    Ok(())
}

#[test]
fn changed_line_ownership_names_outer_owner_of_nested_function_line() -> Result<(), String> {
    // Review placement (RIPR-SPEC-0012) needs the outer owner span for a
    // changed line inside a nested fn; a blank line between functions
    // has no owner at all.
    let root = temp_dir("owner_chain_lines");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    fn clamp(value: i32) -> i32 {
        value.max(0)
    }
    if amount >= threshold { clamp(amount - 10) } else { amount }
}

pub fn unrelated() -> i32 {
    0
}
"#,
    )
    .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;

    let ownership = changed_line_ownership_for_lines(
        &root,
        &[
            (PathBuf::from("src/lib.rs"), 4),
            (PathBuf::from("src/lib.rs"), 8),
            (PathBuf::from("src/lib.rs"), 10),
        ],
    );
    fs::remove_dir_all(&root).map_err(|e| format!("failed to remove temp dir: {e}"))?;
    let ownership = ownership?;

    let owners_at = |owners: &[ChangedLineOwner], line: usize| {
        let mut names = owners
            .iter()
            .filter(|owner| owner.line == line)
            .map(|owner| {
                owner
                    .owner
                    .rsplit("::")
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    assert_eq!(owners_at(&ownership.owners, 4), vec!["clamp"]);
    assert_eq!(
        owners_at(&ownership.enclosing_owners, 4),
        vec!["clamp", "discounted_total"]
    );
    assert!(owners_at(&ownership.owners, 8).is_empty());
    assert!(owners_at(&ownership.enclosing_owners, 8).is_empty());
    assert_eq!(
        owners_at(&ownership.enclosing_owners, 10),
        vec!["unrelated"]
    );
    // #20321: each entry carries its function's whole span, not the changed
    // line alone.
    let mut spans = ownership
        .enclosing_owners
        .iter()
        .map(|owner| (owner.line, owner.owner_lines))
        .collect::<Vec<_>>();
    spans.sort_unstable();
    assert_eq!(spans, vec![(4, (2, 7)), (4, (3, 5)), (10, (9, 11))]);
    Ok(())
}

#[test]
fn repo_analysis_excludes_test_files_from_probe_seed() -> Result<(), String> {
    let root = temp_dir("repo_exclude_tests");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|e| format!("failed to create tests dir: {e}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|e| format!("failed to write Cargo.toml: {e}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn dummy() {
}
"#,
    )
    .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    fs::write(
        root.join("tests/test_file.rs"),
        r#"
#[test]
fn test_with_predicate() {
    let x = 5;
    if x > 3 {
        assert!(true);
    }
}
"#,
    )
    .map_err(|e| format!("failed to write tests/test_file.rs: {e}"))?;

    let out = run_repo_analysis(&AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;

    for finding in &out.findings {
        let file_str = finding.probe.location.file.to_string_lossy().to_lowercase();
        if file_str.contains("test") || file_str.contains("tests") {
            return Err(format!(
                "expected no findings from test files, but found one at {}",
                file_str
            ));
        }
    }
    Ok(())
}

#[test]
fn empty_diff_yields_zero_diff_findings_but_repo_has_findings() -> Result<(), String> {
    let root = temp_dir("repo_vs_diff");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("failed to create src dir: {e}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|e| format!("failed to create tests dir: {e}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|e| format!("failed to write Cargo.toml: {e}"))?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn price(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#,
    )
    .map_err(|e| format!("failed to write src/lib.rs: {e}"))?;
    fs::write(
        root.join("tests/pricing.rs"),
        r#"
#[test]
fn premium_customer_gets_discount() {
    let total = x::price(10000, 100);
    assert!(total > 0);
}
"#,
    )
    .map_err(|e| format!("failed to write tests/pricing.rs: {e}"))?;
    fs::write(
        root.join("empty.patch"),
        r#"diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
"#,
    )
    .map_err(|e| format!("failed to write empty.patch: {e}"))?;

    let diff_out = run_analysis(&AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("empty.patch")),
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;

    if !diff_out.findings.is_empty() {
        return Err("expected zero findings from empty diff".to_string());
    }

    let repo_out = run_repo_analysis(&AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    })?;

    if repo_out.findings.is_empty() {
        return Err("expected at least one finding from repo analysis".to_string());
    }
    Ok(())
}
