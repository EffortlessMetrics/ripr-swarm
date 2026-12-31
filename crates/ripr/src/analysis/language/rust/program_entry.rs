//! The next step for a change in the `main` of a binary (#23112).

use crate::domain::{
    ExposureClass, Finding, NO_INDEXED_RUST_TESTS_NEXT_STEP, NO_STATIC_PATH_NEXT_STEP,
    PROGRAM_ENTRY_NEXT_STEP,
};
use std::path::Path;

/// Replaces the ordinary "add a test that reaches this" advice, which asks for
/// a call of `main`, by the two tests that work. A finding whose step already
/// names something narrower keeps it.
pub(super) fn name_the_program_step(finding: &mut Finding, path: &Path) {
    if finding.class == ExposureClass::NoStaticPath
        && finding.static_limit_kind.is_none()
        && matches!(
            finding.recommended_next_step.as_deref(),
            Some(NO_STATIC_PATH_NEXT_STEP | NO_INDEXED_RUST_TESTS_NEXT_STEP)
        )
        && finding
            .probe
            .owner
            .as_ref()
            .is_some_and(|owner| is_program_entry(&owner.0, path))
    {
        finding.recommended_next_step = Some(PROGRAM_ENTRY_NEXT_STEP.to_string());
    }
}

/// Whether `owner` is the crate-level `main` of a binary Cargo finds by its
/// path: `src/main.rs`, `src/bin/<name>.rs` or `src/bin/<name>/main.rs`. A
/// method or a function of a module named `main` has more owner segments, and
/// a binary at another `[[bin]] path` keeps the ordinary words.
pub(crate) fn is_program_entry(owner: &str, path: &Path) -> bool {
    let path = path.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = path.split('/').collect();
    let cargo_binary = matches!(
        parts.as_slice(),
        [.., "src", "main.rs"] | [.., "src", "bin", _] | [.., "src", "bin", _, "main.rs"]
    );
    cargo_binary
        && owner
            .strip_suffix("::main")
            .is_some_and(|file| file.ends_with(".rs"))
}

#[cfg(test)]
#[path = "program_entry_tests.rs"]
mod tests;
