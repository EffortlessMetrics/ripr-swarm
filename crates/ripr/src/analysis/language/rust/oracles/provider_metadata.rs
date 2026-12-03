//! Projection of an observed offline-provider failure onto the existing limit.
//! No renderer parses stderr or invents a missing-package diagnosis.

use crate::analysis::workspace::MetadataProbeFailure;
use crate::domain::Finding;

const MANUAL_METADATA: &str =
    "cargo metadata --offline --locked --format-version 1 --manifest-path Cargo.toml";
const GENERIC_EDGE: &str = "limitation_first_unresolved_edge: property macro expansion, executable-test collection and owner reach";

pub(super) fn apply(finding: &mut Finding, failure: MetadataProbeFailure) {
    // Keep the existing source-invocation pointer and all non-claims. The
    // supported spelling is not proof of provider identity or target admission.
    finding.evidence.retain(|line| line != GENERIC_EDGE);
    finding.evidence.push(format!(
        "limitation_first_unresolved_edge: offline provider verification; {failure}"
    ));
    finding.evidence.push(
        "Provider identity and target eligibility remain unverified; this failure supplies no generated test, observed value or execution evidence."
            .to_string(),
    );
    finding.recommended_next_step = Some(recovery_step(failure));
}

pub(super) fn recovery_step(failure: MetadataProbeFailure) -> String {
    match failure {
        MetadataProbeFailure::ToolchainPathPin => {
            // Never recommend executing a toolchain path the process owner
            // refused. A manually trusted, installed toolchain is prerequisite.
            "Inspect the repository's toolchain path and select a trusted installed toolchain before rerunning RIPR. No repository-local toolchain was executed or installed."
                .to_string()
        }
        MetadataProbeFailure::CaptureCreate(_)
        | MetadataProbeFailure::CaptureInspect(_)
        | MetadataProbeFailure::CaptureRead(_) => {
            "Check access and free space in the local temporary directory used for Cargo metadata capture, then rerun RIPR. A capture failure does not identify a missing dependency."
                .to_string()
        }
        _ => format!(
            "From the same analysis root and environment, run `{MANUAL_METADATA}` to inspect Cargo's own diagnostic. Check the installed Cargo/toolchain and locked local inputs, then rerun RIPR after addressing the reported problem. RIPR did not fetch dependencies, install a toolchain or retry online."
        ),
    }
}

#[cfg(test)]
mod tests;
