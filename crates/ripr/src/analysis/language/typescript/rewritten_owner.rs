//! RIPR-SPEC-0243: one of several changed lines of a function, beside a test
//! that compares the function's whole result (#21212).
//!
//! The ladder reads one changed line at a time. When it cannot tie that line
//! to an assertion it says so and still reports `weakly_exposed`, a gap. For
//! a function whose only edit is that line this is a fair guess: both versions
//! of the function are known up to one line, and the change-specific rules
//! have looked at the tested inputs. With several changed
//! lines it is not: what the line adds to the result depends on the other
//! changed lines, and an exact assertion on the whole result reads all of them
//! together. The finding then reads `infection_unknown` and names that test.
//! Nothing is credited.
//!
//! These keep the gap, because the finding knows something concrete:
//! - a boundary on a parameter (`if (total > 100)`), where the missing input
//!   can be written down;
//! - an `if` whose arm throws: a test that compares a result never entered it;
//! - a `case "<text>"` whose text no related test names, in any spelling
//!   (`v.isoTime()` names `iso_time`);
//! - a test that checks anything but the owner's own result.

use super::*;

/// The infection shape of this reading.
pub(super) const SHAPE: &str = "several_owner_lines_changed";

/// The assertion the unknown reading names.
pub(super) struct WholeResultCheck {
    pub(super) test_name: String,
    pub(super) test_file: PathBuf,
    pub(super) line: usize,
}

/// The first exact assertion on the whole result of a call to `owner`, when
/// the changed line leaves nothing concrete to ask for.
pub(super) fn whole_result_check(
    owner: &TypeScriptOwner,
    (line, line_text): (usize, &str),
    boundary: &TsPredicateBoundary,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<WholeResultCheck> {
    if !boundary_is_out_of_reach(owner, boundary) || guards_a_throw(owner, line) {
        return None;
    }
    let eligible = || {
        candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
    };
    if let Some(label) = case_label_text(line_text)
        && !eligible().any(|candidate| names_text(&candidate.test.body_text, label))
    {
        return None;
    }
    eligible().find_map(|candidate| {
        let test = candidate.test;
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        test.assertions
            .iter()
            .find(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    && matches!(
                        assertion.oracle_kind,
                        OracleKind::ExactValue | OracleKind::WholeObjectEquality
                    )
                    && assertion_expected_side_is_pinned(assertion)
                    && ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                        .is_some()
            })
            .map(|assertion| WholeResultCheck {
                test_name: test.name.clone(),
                test_file: test.file.clone(),
                line: assertion.line,
            })
    })
}

/// Whether the changed line names no boundary input a test could be given:
/// no comparison was read, or it compares only locals of the owner.
fn boundary_is_out_of_reach(owner: &TypeScriptOwner, boundary: &TsPredicateBoundary) -> bool {
    let TsPredicateBoundary::Parsed { left, right, .. } = boundary else {
        return true;
    };
    let roots = [root_identifier(left), root_identifier(right)];
    let is_parameter = |root: &&str| owner.params.iter().any(|param| param == root);
    !roots.iter().flatten().any(is_parameter)
        && roots
            .iter()
            .flatten()
            .any(|root| declares_local(owner, root))
}

/// Whether `line` opens an `if` arm that starts with a `throw`.
fn guards_a_throw(owner: &TypeScriptOwner, line: usize) -> bool {
    let Some((source, offset)) = owner
        .source_text
        .as_deref()
        .zip(line.checked_sub(owner.start_line))
    else {
        return false;
    };
    let mut lines = source
        .lines()
        .skip(offset)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let Some(header) = lines.next() else {
        return false;
    };
    let is_if = ["if ", "if(", "} else if", "else if"]
        .iter()
        .any(|start| header.starts_with(start));
    is_if
        && (header.contains("throw ")
            || (header.ends_with(['{', ')'])
                && lines.next().is_some_and(|arm| arm.starts_with("throw "))))
}

/// `entry` of `entry.index`, or `None` for a literal.
fn root_identifier(operand: &str) -> Option<&str> {
    let operand = operand.trim_start_matches(['-', '+', '!', ' ']);
    let end = operand.find(|ch| !is_word(ch)).unwrap_or(operand.len());
    let root = operand.get(..end)?;
    (root.starts_with(|ch: char| !ch.is_ascii_digit())
        && !matches!(root, "true" | "false" | "null" | "undefined" | "this"))
    .then_some(root)
}

/// `const name`, `let name` or `var name` in the owner, a loop header included.
fn declares_local(owner: &TypeScriptOwner, name: &str) -> bool {
    owner.source_text.as_deref().is_some_and(|source| {
        ["const ", "let ", "var "].iter().any(|keyword| {
            source.match_indices(keyword).any(|(at, _)| {
                source[at + keyword.len()..]
                    .trim_start()
                    .strip_prefix(name)
                    .is_some_and(|rest| !rest.starts_with(is_word))
            })
        })
    })
}

/// The text of a `case "<text>":` label.
fn case_label_text(line: &str) -> Option<&str> {
    let label = line.trim().strip_prefix("case ")?.trim_start();
    let quote = label.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let text = label.get(1..)?;
    text.get(..text.find(quote)?)
        .filter(|text| !text.is_empty())
}

/// Whether a word or a string of `body` reads as `label` once case, `_` and
/// `-` are dropped.
fn names_text(body: &str, label: &str) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = plain(label);
    body.contains(label)
        || (!wanted.is_empty()
            && body
                .split(|ch| !(is_word(ch) || ch == '-'))
                .any(|word| plain(word) == wanted))
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}
