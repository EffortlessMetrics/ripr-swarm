//! Lines of the `Start here` screen that would repeat one already printed
//! (#20589).

use crate::domain::Finding;

/// What the `Next` block prints instead of a refusal the `Safe next action`
/// line has already explained.
const REFUSAL_ALREADY_EXPLAINED: &str =
    "no repair start offered: see the Safe next action above for why and what to do";

/// The refusal advisory for a finding with no repair start, or a short
/// pointer when the `Safe next action` line of the same report already says
/// that no repair command will route the finding and gives the same reason.
/// `report` is the text rendered so far. Any reason the action line does not
/// carry keeps the producer's full advisory.
pub(super) fn refusal_line(report: &str, advisory: String) -> String {
    if explained_above(report, &advisory) {
        REFUSAL_ALREADY_EXPLAINED.to_string()
    } else {
        advisory
    }
}

fn explained_above(report: &str, advisory: &str) -> bool {
    let Some(action) = report
        .lines()
        .rev()
        .find(|line| line.starts_with("  Safe next action: "))
    else {
        return false;
    };
    if !action.contains("`ripr first-pr` will not route it") {
        return false;
    }
    if let Some((_, rest)) =
        advisory.split_once("no repair start offered: ripr has no complete repair packet for this ")
    {
        let Some(reason) = rest
            .split_once(" finding (")
            .and_then(|(_, rest)| rest.rsplit_once("); "))
            .map(|(reason, _)| reason)
        else {
            return false;
        };
        // The action line words an analysis limit as `an analysis limit (X)`.
        return match reason.strip_prefix("analysis limit: ") {
            Some(limit) => action.contains(&format!("an analysis limit ({limit})")),
            None => action.contains(reason),
        };
    }
    // The Python advisory without a reason of its own.
    advisory.starts_with(
        "no repair start offered: ripr has no startable repair packet for this Python finding yet",
    )
}

/// The one line that names the two other views of the same run.
/// `rerun` is the flags before the format value (`rerun_format_flags`, #20454).
pub(super) fn more_views(rerun: &str) -> String {
    format!("More: rerun with {rerun} human-full (full evidence) or {rerun} json (machine data)\n")
}

/// The currentness a `Hidden:` row adds after its class when the omitted set
/// mixes categories (#7643). A lower-priority candidate is the ordinary case
/// and gets no label: the count line above the rows says how many there are,
/// and every row that is not one names its category.
pub(super) fn currentness_suffix(finding: &Finding, label: bool) -> String {
    match super::hidden_bullet_currentness(finding) {
        super::LOWER_PRIORITY_CANDIDATE => String::new(),
        category if label => format!(", {category}"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
