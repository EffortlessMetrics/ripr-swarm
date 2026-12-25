//! Names the changed files an otherwise finished analysis did not read.
//!
//! In a repository that mixes languages, almost every pull request can touch
//! a file RIPR has no reader for, or one whose reader is switched off. The
//! analysis of the other files did finish, so "did not complete" gave the
//! reader a warning with no cause and nothing to do.

use serde_json::Value;

/// The note for a report whose only limitations are files in another
/// language. `None` when any part of the analysis stopped for another reason,
/// or a limitation does not say which files it means: those keep the general
/// "did not complete" note.
pub(crate) fn note(report: &Value) -> Option<String> {
    let limitations = report["analysis_outcome"]["outcome"]["limitations"].as_array()?;
    let parts = limitations
        .iter()
        .map(unread_files)
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "RIPR did not read every file this pull request changes: {}. Check those files with their own tests; this is not a clean result for them.",
        parts.join("; ")
    ))
}

fn unread_files(limitation: &Value) -> Option<String> {
    let detail = limitation["bounded_detail"].as_str()?;
    match limitation["kind"].as_str()? {
        "language_scope_unsupported" => {
            let (_, rest) = detail.split_once(" in languages ripr does not analyze (")?;
            let (languages, _) = rest.split_once(')')?;
            Some(format!(
                "it does not analyze some of their languages ({languages})"
            ))
        }
        "language_adapter_unavailable" => {
            let (language, rest) = detail.split_once(" changed ")?;
            let setting = match language {
                "python" => "python",
                "typescript" | "javascript" => "typescript",
                _ => return None,
            };
            if !rest.ends_with(" preview adapter was not enabled or available") {
                return None;
            }
            let name = match language {
                "python" => "Python",
                "typescript" => "TypeScript",
                _ => "JavaScript",
            };
            Some(format!(
                "{name} is not turned on (add `{setting}` to `enabled` under `[languages]` in `ripr.toml`)"
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "unread_files_tests.rs"]
mod tests;
