use super::*;

#[test]
fn ts_js_extension_authority_classifies_exactly_the_routed_surface() {
    // #4116 removal control: deleting any extension from the shared
    // authority must flip at least one of these parity rows.
    let cases = [
        ("ts", Some(TsJsSourceKind::TypeScript)),
        ("tsx", Some(TsJsSourceKind::TypeScript)),
        ("mts", Some(TsJsSourceKind::TypeScript)),
        ("cts", Some(TsJsSourceKind::TypeScript)),
        ("js", Some(TsJsSourceKind::JavaScript)),
        ("jsx", Some(TsJsSourceKind::JavaScript)),
        ("mjs", Some(TsJsSourceKind::JavaScript)),
        ("cjs", Some(TsJsSourceKind::JavaScript)),
    ];

    for (extension, expected) in cases {
        assert_eq!(ts_js_source_kind(extension), expected, ".{extension}");
        assert!(is_ts_js_source_extension(extension), ".{extension}");
    }

    // Near-misses and unrelated extensions stay unknown; matching is
    // exact, never substring or final-character based.
    for extension in ["mt", "cj", "mjsx", "ctsx", "ts2", "tsx?", "py", "rs", ""] {
        assert_eq!(ts_js_source_kind(extension), None, ".{extension}");
        assert!(!is_ts_js_source_extension(extension), ".{extension}");
    }
}
