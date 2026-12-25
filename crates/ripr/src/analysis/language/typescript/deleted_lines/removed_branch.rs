//! Statements deleted together with the branch they sat in (#20891).
//!
//! ```diff
//! -    if (opts.tokens) {
//! -      tokens.push(token);
//! -    }
//! +    if (opts.tokens) {}
//! ```
//!
//! `tokens.push(token)` ran only on an input that takes the branch. When the
//! row of the branch itself is not credited, no test is shown to supply such
//! an input, and the deleted statement cannot claim more.

use super::super::Finding;
use super::super::paths::normalized_path;
use super::RemovedCode;
use crate::analysis::diff::ChangedLine;
use crate::domain::ExposureClass;
use std::collections::BTreeMap;

/// A block a removed line opened, with the round-bracket depth it interrupts.
struct Open {
    /// The first old line of the header when the block is a branch.
    branch: Option<usize>,
    parens: isize,
}

/// For each removed line, the old lines that open the removed branches it
/// sits in. Each run is read once in old-file order; a header that wraps
/// (`if (` / `a &&` / `b` / `) {`) is named by its first line.
pub(super) fn branch_openers(runs: &[Vec<RemovedCode<'_>>]) -> BTreeMap<usize, Vec<usize>> {
    let mut openers = BTreeMap::new();
    for run in runs {
        let mut open: Vec<Open> = Vec::new();
        let mut parens = 0isize;
        let mut header: Option<(usize, bool)> = None;
        for removed in run {
            let line = removed.line.line;
            let inside: Vec<usize> = open.iter().filter_map(|block| block.branch).collect();
            if !inside.is_empty() {
                openers.insert(line, inside);
            }
            if parens <= 0 || header.is_none() {
                header = Some((line, opens_a_branch(&removed.code)));
            }
            for ch in removed.code.chars() {
                match ch {
                    '(' => parens += 1,
                    ')' => parens -= 1,
                    '{' => {
                        // A brace inside the header's own brackets is an
                        // object or a callback body, not the branch.
                        let branch = header
                            .filter(|(_, branch)| *branch && parens <= 0)
                            .map(|(first, _)| first);
                        open.push(Open { branch, parens });
                        parens = 0;
                    }
                    '}' => {
                        parens = open.pop().map_or(0, |block| block.parens);
                    }
                    _ => {}
                }
            }
        }
    }
    openers
}

/// `if (…`, `} else {`, `else if (…`, `switch (…`, `} catch (…`.
fn opens_a_branch(code: &str) -> bool {
    let code = code.trim_start();
    let code = code.strip_prefix('}').unwrap_or(code).trim_start();
    ["if", "else", "switch", "catch"].iter().any(|keyword| {
        code.strip_prefix(keyword)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '(', '{']))
    })
}

/// Whether the row of the branch opener on old line `opener` is `exposed`:
/// the finding on the added line it pairs with, or its own removed-only one.
pub(super) fn opener_is_credited(
    opener: usize,
    file: &str,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    findings: &[Finding],
    deleted: &[Finding],
) -> bool {
    let paired = counterparts
        .iter()
        .find_map(|(added, removed)| (removed.line == opener).then_some(*added));
    match paired {
        Some(added) => findings.iter().any(|finding| {
            finding.class == ExposureClass::Exposed
                && finding.probe.location.line == added
                && normalized_path(&finding.probe.location.file) == file
        }),
        None => deleted.iter().any(|finding| {
            finding.class == ExposureClass::Exposed && finding.base_line == Some(opener)
        }),
    }
}
