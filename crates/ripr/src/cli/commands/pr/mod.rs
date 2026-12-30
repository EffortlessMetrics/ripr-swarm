//! PR lifecycle CLI adapters (incremental extraction under `cli/commands/pr/`).

mod comments;
mod ledger;

pub(super) fn pr_ledger(args: &[String]) -> Result<(), String> {
    ledger::pr_ledger(args)
}

pub(super) fn pr_comments(args: &[String]) -> Result<(), String> {
    comments::pr_comments(args)
}

#[cfg(test)]
pub(crate) use comments::parse_pr_comments_plan_options;
#[cfg(test)]
pub(crate) use ledger::{
    PR_LEDGER_REQUIRES_PR_NUMBER, parse_pr_evidence_ledger_options,
    refuse_pr_ledger_output_naming_input,
};
