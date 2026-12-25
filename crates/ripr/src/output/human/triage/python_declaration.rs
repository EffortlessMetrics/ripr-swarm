//! Python lines that declare something instead of doing it (#21460).
//!
//! An import, a class or function header, a module-level or class-level
//! statement and the closing line of a statement stand above the code a reader
//! can write a test for. `Start here` uses this only between findings that tie
//! on every other key; no finding is hidden or reclassified by it.

use crate::domain::{Finding, LanguageId};

/// Starts of a line that names something and runs no changed behavior itself.
const DECLARATION_STARTS: [&str; 6] = ["class ", "def ", "async def ", "import ", "from ", "@"];

pub(super) fn is_python_declaration(finding: &Finding) -> bool {
    if finding.language != Some(LanguageId::Python) {
        return false;
    }
    let line = finding.probe.expression.trim_start();
    // The Python adapter writes one `owner_kind:` line per finding:
    // `module_function` is the module body, `class` a class body.
    let outside_a_function = finding.evidence.iter().any(|entry| {
        matches!(
            entry.as_str(),
            "owner_kind: module_function" | "owner_kind: class"
        )
    });
    outside_a_function
        || line.starts_with([')', ']', '}'])
        || DECLARATION_STARTS
            .iter()
            .any(|start| line.starts_with(start))
}

#[cfg(test)]
mod tests;
