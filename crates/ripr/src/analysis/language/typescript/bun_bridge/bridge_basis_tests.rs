#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;
use crate::domain::ConfidenceCap;

#[test]
fn a_discriminated_bridge_is_not_capped_on_the_oracle() {
    let discriminated = bridge_confidence_basis(TypeScriptBunBridgeVerdict::TsDiscriminated);
    assert_eq!(
        discriminated,
        vec![
            ConfidenceCap::PreviewStagesNotModeled,
            ConfidenceCap::SyntaxFirstNoTypeResolution
        ],
        "an Exposed (ts_discriminated) bridge must not be capped on the oracle"
    );
    let missing = bridge_confidence_basis(TypeScriptBunBridgeVerdict::TsMissingResizable);
    assert_eq!(
        missing.last(),
        Some(&ConfidenceCap::DiscriminatorNotEstablished)
    );
    assert_ne!(discriminated, missing);
}
