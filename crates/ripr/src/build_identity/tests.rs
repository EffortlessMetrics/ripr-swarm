#![cfg(not(ripr_lib_test_skip = "build_identity"))]
use super::*;

const SHA: &str = "e4da2d4a0c1b2d3e4f5a6b7c8d9e0f1a2b3c4d5e";
const OTHER_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn version_line_names_the_commit_and_dirty_state() {
    assert_eq!(render_version_line("0.11.0", None, false), "ripr 0.11.0");
    assert_eq!(render_version_line("0.11.0", None, true), "ripr 0.11.0");
    assert_eq!(
        render_version_line("0.11.0", Some(SHA), false),
        format!("ripr 0.11.0 ({SHA})")
    );
    assert_eq!(
        render_version_line("0.11.0", Some(SHA), true),
        format!("ripr 0.11.0 ({SHA}-dirty)")
    );
}

#[test]
fn recorded_commit_is_empty_or_a_full_commit_id() {
    if let Some(commit) = commit() {
        assert!(
            crate::build_commit_record::is_full_commit_id(commit),
            "build.rs recorded a malformed commit: {commit:?}"
        );
    }
    assert!(matches!(COMMIT_DIRTY, "true" | "false"));
}
#[test]
fn cache_identity_binds_the_build_not_only_the_version() {
    assert_eq!(
        render_cache_identity("0.11.0", Some(SHA), false, Some("ignored")),
        format!("0.11.0+{SHA}")
    );
    assert_ne!(
        render_cache_identity("0.11.0", Some(SHA), false, None),
        render_cache_identity("0.11.0", Some(OTHER_SHA), false, None),
        "two clean builds of one version must not share cache entries"
    );
    assert_eq!(
        render_cache_identity("0.11.0", Some(SHA), true, Some("00000000000000aa")),
        format!("0.11.0+{SHA}-dirty+src:00000000000000aa")
    );
    assert_eq!(
        render_cache_identity("0.11.0", None, false, Some("00000000000000aa")),
        "0.11.0+unknown+src:00000000000000aa"
    );
    // Two dirty builds of one commit share entries only when their
    // sources match; an executable's size or timestamp plays no part.
    assert_ne!(
        render_cache_identity("0.11.0", Some(SHA), true, Some("00000000000000aa")),
        render_cache_identity("0.11.0", Some(SHA), true, Some("00000000000000bb")),
        "a dirty build with other sources must not reuse the previous build's entries"
    );
    let first = render_cache_identity("0.11.0", None, false, None);
    assert!(
        first.starts_with(&format!("0.11.0+unknown+process:{}:", std::process::id())),
        "{first}"
    );
    assert_ne!(
        first, "0.11.0",
        "the bare version must never be a cache identity"
    );
}

#[test]
fn live_cache_identity_is_stable_and_names_the_version() {
    let identity = cache_identity();
    assert!(identity.starts_with(concat!(env!("CARGO_PKG_VERSION"), "+")));
    assert_eq!(identity, cache_identity());
    // build.rs records a digest on release builds when no clean commit
    // describes this build; non-release profiles skip the 58+ MB digest
    // and fall back to a per-process identity.
    let described_by_commit = commit().is_some() && !commit_dirty();
    if described_by_commit {
        assert!(
            SOURCE_DIGEST.is_empty(),
            "clean commit build should not set source digest: {SOURCE_DIGEST:?}"
        );
    } else if SOURCE_DIGEST.is_empty() {
        assert!(identity.contains("+process:"), "{identity}");
    } else {
        assert!(
            SOURCE_DIGEST.len() == 16 && SOURCE_DIGEST.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "malformed source digest {SOURCE_DIGEST:?}"
        );
        assert!(
            identity.contains(&format!("+src:{SOURCE_DIGEST}")),
            "{identity}"
        );
    }
}

#[test]
fn every_analysis_feature_set_has_a_distinct_cache_identity() {
    // Keep the source and schema identities fixed while challenging all
    // feature sets, including default versus default + lang-perl.
    for source in [
        render_cache_identity("0.11.0", Some(SHA), false, None),
        render_cache_identity("0.11.0", Some(SHA), true, Some("00000000000000aa")),
        render_cache_identity("0.11.0", None, false, Some("00000000000000aa")),
    ] {
        let mut identities = std::collections::BTreeSet::new();
        for bits in 0u8..32 {
            let identity = with_analysis_features(
                source.clone(),
                [
                    bits & 1 != 0,
                    bits & 2 != 0,
                    bits & 4 != 0,
                    bits & 8 != 0,
                    bits & 16 != 0,
                ],
            );
            assert_ne!(
                identity, source,
                "pre-feature identities must cold-recompute"
            );
            assert!(
                identities.insert(identity),
                "feature set {bits} aliases another"
            );
        }
        assert_eq!(identities.len(), 32);
    }
    assert_eq!(
        with_analysis_features("same-source".to_owned(), [true, true, true, false, false]),
        "same-source+languages:rust=1,typescript=1,python=1,perl=0,julia=0"
    );
    assert_eq!(
        with_analysis_features("same-source".to_owned(), [true, true, true, true, false]),
        "same-source+languages:rust=1,typescript=1,python=1,perl=1,julia=0"
    );
    assert_eq!(
        with_analysis_features("same-source".to_owned(), [true, true, true, false, true]),
        "same-source+languages:rust=1,typescript=1,python=1,perl=0,julia=1"
    );
}

#[test]
fn live_cache_identity_records_the_compiled_analysis_features() {
    let identity = cache_identity();
    for (enabled, present, absent) in [
        (cfg!(feature = "lang-rust"), "rust=1", "rust=0"),
        (
            cfg!(feature = "lang-typescript"),
            "typescript=1",
            "typescript=0",
        ),
        (cfg!(feature = "lang-python"), "python=1", "python=0"),
        (cfg!(feature = "lang-perl"), "perl=1", "perl=0"),
        (cfg!(feature = "lang-julia"), "julia=1", "julia=0"),
    ] {
        assert!(
            identity.contains(if enabled { present } else { absent }),
            "{identity}"
        );
    }
}
