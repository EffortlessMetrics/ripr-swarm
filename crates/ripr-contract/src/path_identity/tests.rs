use super::{
    host_paths_case_insensitive, host_paths_normalization_insensitive, path_identity_key,
    path_identity_key_on, path_identity_key_with,
};
use std::path::Path;

#[test]
fn path_identity_key_is_one_rule_for_separator_case_and_bytes() {
    let upper = Path::new("Src/A\\B.rs");
    let lower = Path::new("src/a/b.rs");
    // Windows-flagged seam: separator rewrite plus ASCII fold.
    assert_eq!(
        path_identity_key_on(upper, true, true),
        path_identity_key_on(lower, true, true)
    );
    // Unix seam: `\` is a filename byte, case is significant.
    assert_ne!(
        path_identity_key_on(upper, false, false),
        path_identity_key_on(lower, false, false)
    );
    assert_ne!(
        path_identity_key_on(Path::new("a\\b.rs"), false, true),
        path_identity_key_on(Path::new("a/b.rs"), false, true)
    );
    // Non-ASCII case variants fold only where the host is case-insensitive.
    assert_eq!(
        path_identity_key_on(Path::new("\u{c9}.rs"), true, true),
        path_identity_key_on(Path::new("\u{e9}.rs"), true, true)
    );
    assert_ne!(
        path_identity_key_on(Path::new("\u{c9}.rs"), false, false),
        path_identity_key_on(Path::new("\u{e9}.rs"), false, false)
    );
}

#[test]
fn nfc_nfd_fold_only_when_normalization_insensitive() {
    let nfc = Path::new("caf\u{e9}/\u{c5}.rs");
    let nfd = Path::new("cafe\u{301}/A\u{30a}.rs");
    // macOS rule (explicit seam): equivalent spellings share a key,
    // including combined with case folding.
    assert_eq!(
        path_identity_key_with(nfc, false, true, true),
        path_identity_key_with(nfd, false, true, true)
    );
    assert_eq!(
        path_identity_key_with(Path::new("CAF\u{c9}.rs"), false, true, true),
        path_identity_key_with(Path::new("cafe\u{301}.rs"), false, true, true)
    );
    // Linux/Windows rule: distinct files keep distinct keys.
    assert_ne!(
        path_identity_key_with(nfc, false, false, false),
        path_identity_key_with(nfd, false, false, false)
    );
    assert_ne!(
        path_identity_key_with(nfc, true, true, false),
        path_identity_key_with(nfd, true, true, false)
    );
    // Genuinely different names never merge under the macOS rule.
    assert_ne!(
        path_identity_key_with(Path::new("\u{e9}.rs"), false, true, true),
        path_identity_key_with(Path::new("e.rs"), false, true, true)
    );
    // U+0130 has a multi-code-point lowercase: not folded to plain `i`.
    assert_ne!(
        path_identity_key_with(Path::new("\u{130}.rs"), false, true, false),
        path_identity_key_with(Path::new("i.rs"), false, true, false)
    );
    assert!(crate::path_unicode::table_is_sorted_and_unique());
}

#[test]
fn one_way_case_folds_never_merge_distinct_windows_names() {
    // NTFS keeps these pairs distinct; folding them would merge files.
    for (left, right) in [
        ("\u{212a}.rs", "k.rs"),
        ("\u{2126}.rs", "\u{3c9}.rs"),
        ("\u{212b}.rs", "\u{e5}.rs"),
        ("\u{1e9e}.rs", "\u{df}.rs"),
    ] {
        for norm in [false, true] {
            assert_ne!(
                path_identity_key_with(Path::new(left), true, true, norm),
                path_identity_key_with(Path::new(right), true, true, norm),
                "{left} vs {right} norm={norm}"
            );
        }
    }
    // U+0130 has a multi-code-point lowercase: without normalization it
    // stays itself and never merges with `i` + combining dot; with the
    // canonical rule it is `I` + dot, which is a true equivalence.
    let dotted = Path::new("\u{130}.rs");
    let spelled = Path::new("i\u{307}.rs");
    assert_ne!(
        path_identity_key_with(dotted, true, true, false),
        path_identity_key_with(spelled, true, true, false)
    );
    assert_eq!(
        path_identity_key_with(dotted, true, true, true),
        path_identity_key_with(spelled, true, true, true)
    );
    // Known conservative miss: NTFS `$UpCase` treats sigma and final
    // sigma as one name; we keep them apart (a missed merge, never a
    // wrong one).
    assert_ne!(
        path_identity_key_with(Path::new("\u{3c3}.rs"), true, true, false),
        path_identity_key_with(Path::new("\u{3c2}.rs"), true, true, false)
    );
}

/// The host-default entry point must pick the macOS rule through
/// `host_paths_normalization_insensitive`; only macOS CI can observe it.
#[cfg(target_os = "macos")]
#[test]
fn host_default_key_folds_nfc_nfd_on_macos() {
    assert!(super::host_paths_normalization_insensitive());
    assert_eq!(
        path_identity_key_on(Path::new("caf\u{e9}"), false, true),
        path_identity_key_on(Path::new("cafe\u{301}"), false, true)
    );
}

#[test]
fn reversible_non_ascii_case_pairs_fold() {
    for (upper, lower) in [
        ("\u{393}.rs", "\u{3b3}.rs"),
        ("\u{3a3}.rs", "\u{3c3}.rs"),
        ("\u{416}.rs", "\u{436}.rs"),
        ("\u{c9}.rs", "\u{e9}.rs"),
    ] {
        assert_eq!(
            path_identity_key_with(Path::new(upper), false, true, false),
            path_identity_key_with(Path::new(lower), false, true, false)
        );
        assert_ne!(
            path_identity_key_with(Path::new(upper), false, false, false),
            path_identity_key_with(Path::new(lower), false, false, false)
        );
    }
}

#[test]
fn normalization_folding_is_independent_of_case_and_stays_partial() {
    // case=false + norm=true: canonical equivalence folds, case does not.
    assert_eq!(
        path_identity_key_with(Path::new("\u{e9}.rs"), false, false, true),
        path_identity_key_with(Path::new("e\u{301}.rs"), false, false, true)
    );
    assert_ne!(
        path_identity_key_with(Path::new("\u{c9}.rs"), false, false, true),
        path_identity_key_with(Path::new("\u{e9}.rs"), false, false, true)
    );
    // Deep decomposition: U+1E69 = s + dot below + dot above.
    assert_eq!(
        path_identity_key_with(Path::new("\u{1e69}"), false, true, true),
        path_identity_key_with(Path::new("s\u{323}\u{307}"), false, true, true)
    );
    // Greek tonos and Cyrillic short i.
    assert_eq!(
        path_identity_key_with(Path::new("\u{3ac}"), false, true, true),
        path_identity_key_with(Path::new("\u{3b1}\u{301}"), false, true, true)
    );
    assert_eq!(
        path_identity_key_with(Path::new("\u{419}"), false, true, true),
        path_identity_key_with(Path::new("\u{438}\u{306}"), false, true, true)
    );
    // Singleton canonical decomposition (U+0374 -> U+02B9) is folded.
    assert_eq!(
        path_identity_key_with(Path::new("\u{374}"), false, false, true),
        path_identity_key_with(Path::new("\u{2b9}"), false, false, true)
    );
    // Outside the table (Hangul syllable vs jamo, Devanagari composition
    // exclusion, Angstrom sign) stays distinct: partial coverage fails
    // closed.
    for (left, right) in [
        ("\u{ac00}", "\u{1100}\u{1161}"),
        ("\u{958}", "\u{915}\u{93c}"),
        ("\u{212b}", "A\u{30a}"),
    ] {
        assert_ne!(
            path_identity_key_with(Path::new(left), false, true, true),
            path_identity_key_with(Path::new(right), false, true, true),
            "{left} vs {right}"
        );
    }
}

#[cfg(unix)]
#[test]
fn path_identity_key_keeps_distinct_non_utf8_paths_distinct() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let first = Path::new(OsStr::from_bytes(b"/w/a\xFF"));
    let second = Path::new(OsStr::from_bytes(b"/w/a\xFE"));
    assert_ne!(
        path_identity_key_on(first, false, false),
        path_identity_key_on(second, false, false)
    );
    assert_ne!(
        path_identity_key_on(first, true, true),
        path_identity_key_on(Path::new("/w/a\u{fffd}"), true, true)
    );
}

#[test]
fn host_predicate_matches_target_platform() {
    assert_eq!(
        host_paths_case_insensitive(),
        cfg!(any(windows, target_os = "macos"))
    );
    if cfg!(target_os = "linux") {
        assert!(!super::host_paths_case_insensitive());
    }
    // Only macOS APFS treats NFC and NFD spellings as one file; Linux and
    // Windows keep the code points, so the predicate is false there.
    assert_eq!(
        host_paths_normalization_insensitive(),
        cfg!(target_os = "macos")
    );
}

/// The host form folds case only on a case-insensitive host and never
/// returns an empty or placeholder key for an ordinary path.
#[test]
fn host_key_follows_the_host_case_rule() {
    let key = path_identity_key(Path::new("Src/Lib.rs"));
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(key, "src/lib.rs");
    } else {
        assert_eq!(key, "Src/Lib.rs");
    }
}

/// Case-insensitive keys fold canonical equivalence only on a host that
/// also ignores normalization (macOS); elsewhere a composed `é` keeps its
/// own code point and stays distinct from the decomposed spelling.
#[test]
fn case_insensitive_key_folds_normalization_only_on_a_normalizing_host() {
    let composed = path_identity_key_on(Path::new("Caf\u{e9}.rs"), false, true);
    let decomposed = path_identity_key_on(Path::new("Cafe\u{301}.rs"), false, true);
    // Branch on the target, not on the predicate under test.
    if cfg!(target_os = "macos") {
        assert_eq!(composed, decomposed);
    } else {
        assert_eq!(composed, "caf\u{e9}.rs");
        assert_eq!(decomposed, "cafe\u{301}.rs");
    }
    assert_eq!(
        path_identity_key_on(Path::new("Caf\u{e9}.rs"), false, false),
        "Caf\u{e9}.rs",
        "no folding at all when the caller asks for none"
    );
}
