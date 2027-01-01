use super::ExposureClass;
use std::collections::HashSet;

fn all_exposure_classes() -> [ExposureClass; 7] {
    [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ]
}

#[test]
fn exposure_class_strings_match_contract_terms() {
    let cases = [
        (ExposureClass::Exposed, "exposed"),
        (ExposureClass::WeaklyExposed, "weakly_exposed"),
        (ExposureClass::ReachableUnrevealed, "reachable_unrevealed"),
        (ExposureClass::NoStaticPath, "no_static_path"),
        (ExposureClass::InfectionUnknown, "infection_unknown"),
        (ExposureClass::PropagationUnknown, "propagation_unknown"),
        (ExposureClass::StaticUnknown, "static_unknown"),
    ];

    for (class, expected) in cases {
        assert_eq!(class.as_str(), expected);
    }
}

/// Declaration index of each variant. The exhaustive match makes a new
/// variant a compile error here; the new arm takes the next index. The
/// compiler does not check `LAST_DECLARED` or the count it implies.
fn declaration_index(class: &ExposureClass) -> usize {
    match class {
        ExposureClass::Exposed => 0,
        ExposureClass::WeaklyExposed => 1,
        ExposureClass::ReachableUnrevealed => 2,
        ExposureClass::NoStaticPath => 3,
        ExposureClass::InfectionUnknown => 4,
        ExposureClass::PropagationUnknown => 5,
        ExposureClass::StaticUnknown => 6,
    }
}

/// The last declared variant. The compiler does NOT check this: whoever
/// adds a variant must move it to the new variant by hand, together with
/// the new `declaration_index` arm, which grows the expected count and
/// fails this test until `ALL` lists the new entry.
const LAST_DECLARED: ExposureClass = ExposureClass::StaticUnknown;

#[test]
fn all_lists_every_variant() {
    let expected = declaration_index(&LAST_DECLARED) + 1;
    assert_eq!(
        ExposureClass::ALL.len(),
        expected,
        "ALL must list every declared variant"
    );
    let seen: HashSet<usize> = ExposureClass::ALL.iter().map(declaration_index).collect();
    for index in 0..expected {
        assert!(
            seen.contains(&index),
            "ALL is missing variant index {index}"
        );
    }
}

#[test]
fn exposure_class_severities_match_output_expectations() {
    let cases = [
        (ExposureClass::Exposed, "info"),
        (ExposureClass::WeaklyExposed, "warning"),
        (ExposureClass::ReachableUnrevealed, "warning"),
        (ExposureClass::NoStaticPath, "warning"),
        (ExposureClass::InfectionUnknown, "warning"),
        (ExposureClass::PropagationUnknown, "note"),
        (ExposureClass::StaticUnknown, "note"),
    ];

    for (class, expected) in cases {
        assert_eq!(class.severity(), expected);
    }
}

#[test]
fn stop_reason_requirement_is_only_for_unknown_classes() {
    assert!(!ExposureClass::Exposed.requires_stop_reason());
    assert!(!ExposureClass::WeaklyExposed.requires_stop_reason());
    assert!(!ExposureClass::ReachableUnrevealed.requires_stop_reason());
    assert!(!ExposureClass::NoStaticPath.requires_stop_reason());
    assert!(ExposureClass::InfectionUnknown.requires_stop_reason());
    assert!(ExposureClass::PropagationUnknown.requires_stop_reason());
    assert!(ExposureClass::StaticUnknown.requires_stop_reason());
}

#[test]
fn exposure_class_contract_terms_are_unique() {
    let mut seen = HashSet::new();

    for class in all_exposure_classes() {
        assert!(
            seen.insert(class.as_str()),
            "duplicate contract term found for {}",
            class.as_str()
        );
    }

    assert_eq!(seen.len(), 7, "every class should map to a unique term");
}

#[test]
fn exposure_class_severity_values_stay_in_supported_set() {
    let supported = HashSet::from(["info", "warning", "note"]);
    for class in all_exposure_classes() {
        assert!(
            supported.contains(class.severity()),
            "unsupported severity {} for {}",
            class.severity(),
            class.as_str()
        );
    }
}

/// The bounded digest names each class with one plain word; the three
/// unknown classes share `unknown` there and are told apart only by the
/// stage label, which every other class leaves as its plain word.
#[test]
fn plain_labels_share_unknown_and_the_stage_label_separates_it() {
    let cases = [
        (ExposureClass::Exposed, "exposed", "exposed"),
        (ExposureClass::WeaklyExposed, "weak", "weak"),
        (
            ExposureClass::ReachableUnrevealed,
            "unrevealed",
            "unrevealed",
        ),
        (ExposureClass::NoStaticPath, "no path", "no path"),
        (
            ExposureClass::InfectionUnknown,
            "unknown",
            "unknown: infection unclear",
        ),
        (
            ExposureClass::PropagationUnknown,
            "unknown",
            "unknown: propagation unclear",
        ),
        (
            ExposureClass::StaticUnknown,
            "unknown",
            "unknown: static analysis limited",
        ),
    ];
    for (class, plain, staged) in cases {
        assert_eq!(class.plain_label(), plain, "{}", class.as_str());
        assert_eq!(class.plain_label_with_stage(), staged, "{}", class.as_str());
        assert_eq!(class.human_lead(), format!("{plain} ("));
    }
    let staged: HashSet<&str> = all_exposure_classes()
        .iter()
        .map(|class| class.plain_label_with_stage())
        .collect();
    assert_eq!(staged.len(), 7, "every class has a distinct staged label");
}

/// Glosses are prose: distinct per class, never a schema token, and the
/// static-unknown gloss says it is not a verdict.
#[test]
fn plain_glosses_are_distinct_prose_without_schema_tokens() {
    let glosses: HashSet<&str> = all_exposure_classes()
        .iter()
        .map(|class| class.plain_gloss())
        .collect();
    assert_eq!(glosses.len(), 7);
    for class in all_exposure_classes() {
        let gloss = class.plain_gloss();
        assert!(gloss.contains(' '), "{gloss}");
        for other in all_exposure_classes() {
            assert!(!gloss.contains(other.as_str()), "{gloss}");
        }
    }
    assert_eq!(
        ExposureClass::Exposed.plain_gloss(),
        "tests appear to notice the change"
    );
    assert!(
        ExposureClass::StaticUnknown
            .plain_gloss()
            .ends_with("(analysis limited, not a verdict)")
    );
}
