use super::satisfies;

#[test]
fn cargo_requirement_operators_bound_the_locked_release() {
    for (requirement, version, expected) in [
        // Bare and caret.
        ("1", "1.0.154", true),
        ("1.0.150", "1.0.154", true),
        ("1.0.155", "1.0.154", false),
        ("^1.2", "1.9.0", true),
        ("^1.2", "2.0.0", false),
        ("0.14", "0.14.0", true),
        ("0.14", "0.15.0", false),
        ("^0.0.3", "0.0.3", true),
        ("^0.0.3", "0.0.4", false),
        ("^0.0", "0.0.9", true),
        ("^0.0", "0.1.0", false),
        ("0", "0.9.9", true),
        ("0", "1.0.0", false),
        // Exact.
        ("=1.0.154", "1.0.154", true),
        ("=1.0.149", "1.0.154", false),
        ("= 1.0.154", "1.0.154", true),
        ("=1.0", "1.0.154", true),
        ("=1", "1.9.0", true),
        ("=1", "2.0.0", false),
        // Tilde.
        ("~1.2.3", "1.2.9", true),
        ("~1.2.3", "1.3.0", false),
        ("~1.2", "1.2.0", true),
        ("~1", "1.9.9", true),
        ("~1", "2.0.0", false),
        // Comparisons and ranges.
        (">=1.0.150, <1.0.155", "1.0.154", true),
        (">=1.0.150, <1.0.154", "1.0.154", false),
        (">1.0.153", "1.0.154", true),
        (">1.0", "1.0.154", false),
        (">1.0", "1.1.0", true),
        ("<=1.0", "1.0.154", true),
        ("<=1.0.153", "1.0.154", false),
        ("<2", "1.99.0", true),
        // Wildcards.
        ("*", "1.0.154", true),
        ("1.*", "1.0.154", true),
        ("1.*", "2.0.0", false),
        ("1.0.x", "1.0.154", true),
        ("1.1.*", "1.0.154", false),
        // Pre-releases match only an exact comparator on themselves.
        ("=0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", true),
        ("0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", true),
        ("0.0.0-2026-10-25-0157", "0.0.0-2026-10-25-0158", false),
        ("0", "0.0.0-2026-10-25-0158", false),
        ("*", "0.0.0-2026-10-25-0158", false),
        (">=0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", false),
        ("^1.0.0-alpha", "1.0.0", false),
        // Build metadata is ignored.
        ("=1.0.154+build.5", "1.0.154", true),
    ] {
        assert_eq!(
            satisfies(requirement, version),
            expected,
            "{requirement} against {version}"
        );
    }
}

#[test]
fn an_unparsable_requirement_or_version_is_never_satisfied() {
    for (requirement, version) in [
        ("", "1.0.0"),
        ("latest", "1.0.0"),
        ("1.0.0.0", "1.0.0"),
        ("01.0", "1.0.0"),
        (">=*", "1.0.0"),
        ("=1.*", "1.0.0"),
        ("*.1", "1.0.0"),
        ("1.0, ", "1.0.0"),
        ("1 || 2", "1.0.0"),
        ("1.0-pre", "1.0.0"),
        ("1", "1.0"),
        ("1", "v1.0.0"),
        // #17169: an empty pre-release or build suffix is not a version, so
        // it must not read as the bare release.
        ("=1.54.1-", "1.54.1"),
        ("=1.54.1+", "1.54.1"),
        ("1.54.1-+build", "1.54.1"),
        ("=1.54.1+build.", "1.54.1"),
        ("=1.54.1-alpha..1", "1.54.1"),
        ("=1.54.1-01", "1.54.1-01"),
        ("=1.54.1-a_b", "1.54.1-a_b"),
        ("1", "1.54.1-"),
        ("1", "1.54.1+"),
        // #17169: a bound past u64::MAX must not wrap to a lower bound.
        (">1.54.18446744073709551615", "1.54.1"),
        ("^18446744073709551615", "1.54.1"),
        ("~1.18446744073709551615", "1.54.1"),
        ("=1.54.18446744073709551615", "1.54.1"),
        (">18446744073709551615", "1.54.1"),
        ("<=1.18446744073709551615", "1.54.1"),
    ] {
        assert!(
            !satisfies(requirement, version),
            "{requirement:?} against {version:?} must fail closed"
        );
    }
}
