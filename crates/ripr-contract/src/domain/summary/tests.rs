use super::Summary;
use crate::domain::ExposureClass;

#[test]
fn default_summary_starts_with_zero_counts() {
    let summary = Summary::default();

    assert_eq!(summary.changed_rust_files, 0);
    assert!(summary.changed_files_by_language.is_empty());
    assert_eq!(summary.probes, 0);
    assert_eq!(summary.findings, 0);
    assert_eq!(summary.exposed, 0);
    assert_eq!(summary.weakly_exposed, 0);
    assert_eq!(summary.reachable_unrevealed, 0);
    assert_eq!(summary.no_static_path, 0);
    assert_eq!(summary.infection_unknown, 0);
    assert_eq!(summary.propagation_unknown, 0);
    assert_eq!(summary.static_unknown, 0);
}

#[test]
fn record_changed_files_by_language_merges_and_stays_sorted() {
    let mut summary = Summary::default();

    summary.record_changed_files_by_language("rust", 2);
    summary.record_changed_files_by_language("python", 5);
    summary.record_changed_files_by_language("rust", 1);

    let entries: Vec<(&str, usize)> = summary
        .changed_files_by_language
        .iter()
        .map(|count| (count.language.as_str(), count.files))
        .collect();
    assert_eq!(entries, vec![("python", 5), ("rust", 3)]);
}

#[test]
fn increment_exposure_class_counts_each_class() {
    let mut summary = Summary::default();

    let classes = [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ];

    for class in classes {
        summary.increment_exposure_class(&class);
    }

    assert_eq!(summary.exposed, 1);
    assert_eq!(summary.weakly_exposed, 1);
    assert_eq!(summary.reachable_unrevealed, 1);
    assert_eq!(summary.no_static_path, 1);
    assert_eq!(summary.infection_unknown, 1);
    assert_eq!(summary.propagation_unknown, 1);
    assert_eq!(summary.static_unknown, 1);
}

#[test]
fn decrement_exposure_class_reverses_increment_and_saturates_at_zero() {
    let mut summary = Summary::default();

    summary.increment_exposure_class(&ExposureClass::WeaklyExposed);
    summary.decrement_exposure_class(&ExposureClass::WeaklyExposed);
    assert_eq!(summary.weakly_exposed, 0);

    // Saturating: a policy bug must never underflow a bucket.
    summary.decrement_exposure_class(&ExposureClass::WeaklyExposed);
    assert_eq!(summary.weakly_exposed, 0);
}

#[test]
fn increment_exposure_class_accumulates_repeated_classes() {
    let mut summary = Summary::default();

    summary.increment_exposure_class(&ExposureClass::NoStaticPath);
    summary.increment_exposure_class(&ExposureClass::NoStaticPath);
    summary.increment_exposure_class(&ExposureClass::NoStaticPath);

    assert_eq!(summary.no_static_path, 3);
}
