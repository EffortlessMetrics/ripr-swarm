//! PR lifecycle CLI adapters (incremental extraction under `cli/commands/pr/`).

mod comments;
mod ledger;
mod review;

pub(super) fn pr_ledger(args: &[String]) -> Result<(), String> {
    ledger::pr_ledger(args)
}

pub(super) fn pr_comments(args: &[String]) -> Result<(), String> {
    comments::pr_comments(args)
}

pub(super) fn pr_review(args: &[String]) -> Result<(), String> {
    review::pr_review(args)
}

#[cfg(test)]
pub(crate) use comments::parse_pr_comments_plan_options;
#[cfg(test)]
pub(crate) use ledger::{
    PR_LEDGER_REQUIRES_PR_NUMBER, parse_pr_evidence_ledger_options,
    refuse_pr_ledger_output_naming_input,
};
#[cfg(test)]
pub(crate) use review::{
    PR_REVIEW_FRONT_PANEL_REQUIRES_INPUT, parse_pr_review_front_panel_options,
};
