#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::scip"))]
use super::PINNED_PROTO_SHA256;
use sha2::{Digest, Sha256};

/// Drift gate: editing the vendored proto without regenerating and
/// re-pinning fails here. It binds the pin, not the generator output, so
/// regeneration itself stays a reviewed step.
#[test]
fn vendored_proto_matches_the_pin_the_generated_bindings_were_built_from() -> Result<(), String> {
    let proto = include_bytes!("../../../vendor/scip.proto");
    let actual: String = Sha256::digest(proto)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != PINNED_PROTO_SHA256 {
        return Err(format!(
            "vendor/scip.proto digest {actual} differs from pinned {PINNED_PROTO_SHA256}; \
                 regenerate analysis/scip/generated/scip.rs and update the pin"
        ));
    }
    Ok(())
}
