#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

/// The refusal recorded for test `t` of `source`, read with the package's
/// default features `defaults`; `Some(None)` is an admitted test.
fn refusal_of(source: &str, defaults: Option<&[&str]>) -> Option<Option<AssertionContextRefusal>> {
    let defaults: Option<BTreeSet<String>> =
        defaults.map(|names| names.iter().map(|name| name.to_string()).collect());
    let pins = owner_pin_assertions_with_default_features(
        source,
        TRUSTED_MACRO_NAMES,
        false,
        defaults.as_ref(),
    );
    assert!(pins.parsed, "{source}");
    pins.functions
        .iter()
        .find(|(key, _)| key.2 == "t")
        .map(|(_, function)| function.refusal.clone())
}

const BODY: &str = "#[test]\nfn t() {\n    assert_eq!(f(1), 1);\n}\n";

/// #8780: a gate the package's default features switch on is compiled by
/// a plain `cargo test`, wherever it sits above the test.
#[test]
fn a_default_enabled_feature_gate_does_not_refuse_the_test() {
    for gated in [
        format!("#![cfg(feature = \"slow\")]\n{BODY}"),
        format!("#[cfg(feature = \"slow\")]\n{BODY}"),
        format!("#[cfg(all(test, feature = \"slow\"))]\nmod tests {{\n{BODY}}}\n"),
        format!(
            "#[cfg(test)]\nmod tests {{\n#[cfg(any(feature = \"other\", feature = \"slow\"))]\n{BODY}}}\n"
        ),
    ] {
        assert_eq!(refusal_of(&gated, Some(&["slow"])), Some(None), "{gated}");
        // The same source without that default keeps its refusal, and so
        // does a read with no manifest authority.
        for defaults in [Some(&["std"][..]), Some(&[][..]), None] {
            assert!(
                matches!(
                    refusal_of(&gated, defaults),
                    Some(Some(
                        AssertionContextRefusal::GatedItem(_)
                            | AssertionContextRefusal::TestAttribute(_)
                    ))
                ),
                "{defaults:?}: {gated}"
            );
        }
    }
}

/// Only a provably true plain `cfg` is resolved: a negation, a target
/// atom, a `cfg_attr`, a second unresolved gate and an `#[ignore]` keep
/// refusing although `slow` is a default feature.
#[test]
fn a_gate_default_features_do_not_settle_still_refuses() {
    for gated in [
        format!("#![cfg(not(feature = \"slow\"))]\n{BODY}"),
        format!("#![cfg(not(feature = \"absent\"))]\n{BODY}"),
        format!("#![cfg(all(feature = \"slow\", unix))]\n{BODY}"),
        format!("#![cfg(feature = \"slow\")]\n#[cfg(feature = \"absent\")]\n{BODY}"),
        format!("#[cfg_attr(feature = \"slow\", ignore)]\n{BODY}"),
        format!("#![cfg(feature = \"slow\")]\n#[ignore]\n{BODY}"),
        format!("#![cfg(any())]\n{BODY}"),
    ] {
        assert!(
            matches!(refusal_of(&gated, Some(&["slow"])), Some(Some(_))),
            "{gated}"
        );
    }
}
