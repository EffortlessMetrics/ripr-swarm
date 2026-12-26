//! Plain words for the passive per-line hint on a withheld preview finding
//! (#13442, #19689). The hint used to print the class token and the qualified
//! owner id (`no_static_path for typescript:source/utils/normalize.ts::f`);
//! the Rust withheld marker already spoke plain words, so the preview row now
//! uses the same vocabulary. The typed `data.class`/`data.classes` fields keep
//! the tokens for tools.

use crate::domain::ExposureClass;

/// The plain words for one finding class. Static terms only: this names what
/// the static evidence shows, never a runtime outcome.
pub(super) fn class_phrase(class: &ExposureClass) -> &'static str {
    match class {
        ExposureClass::NoStaticPath => "no static test path found",
        ExposureClass::WeaklyExposed => "weak static evidence",
        ExposureClass::ReachableUnrevealed => "a related test with no apparent check",
        ExposureClass::Exposed => "tests appear to notice the change",
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => "unclear static evidence",
    }
}

/// The function name of an owner id. Preview owners are
/// `<language>:<path>::<name>`; the hint already sits on the changed line,
/// so only the last segment is shown. An owner without `::` is kept whole.
pub(super) fn owner_name(owner: &str) -> &str {
    owner.rsplit_once("::").map_or(owner, |(_, name)| name)
}

#[cfg(test)]
mod tests;
