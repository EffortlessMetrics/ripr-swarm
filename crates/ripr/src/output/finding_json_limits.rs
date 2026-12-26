//! Shared per-finding caps for `check --format json` emission.

/// Maximum related-test rows serialized per finding in check JSON.
pub(crate) const MAX_RELATED_TESTS_PER_FINDING_JSON: usize = 8;
