use crate::cli::command::CliCommand;
use crate::cli::{CommandError, commands, help, help_json, rerun};

pub(super) fn execute(command: CliCommand) -> Result<(), CommandError> {
    match command {
        CliCommand::Help => {
            help::print_help();
            Ok(())
        }
        CliCommand::HelpAll => {
            help::print_help_all();
            Ok(())
        }
        CliCommand::HelpWorkflow(name) => {
            help::print_workflow(name.as_deref()).map_err(CommandError::from)
        }
        CliCommand::HelpJson => help_json::print_help_json().map_err(CommandError::from),
        CliCommand::Version => {
            println!("{}", crate::build_identity::version_line());
            Ok(())
        }
        CliCommand::Init(args) => commands::init(&args).map_err(CommandError::from),
        CliCommand::Config(args) => commands::config(&args).map_err(CommandError::from),
        CliCommand::Pilot(args) => commands::pilot(&args).map_err(CommandError::from),
        CliCommand::Outcome(args) => commands::outcome(&args).map_err(CommandError::from),
        CliCommand::EvidenceHealth(args) => {
            commands::evidence_health(&args).map_err(CommandError::from)
        }
        CliCommand::ReviewComments(args) => {
            commands::review_comments(&args).map_err(CommandError::from)
        }
        // Gate blocked decisions carry the Decision variant (exit code 3).
        CliCommand::Gate(args) => commands::gate(&args),
        CliCommand::Baseline(args) => commands::baseline(&args).map_err(CommandError::from),
        CliCommand::Zero(args) => commands::zero(&args).map_err(CommandError::from),
        CliCommand::Policy(args) => commands::policy(&args).map_err(CommandError::from),
        CliCommand::PrLedger(args) => commands::pr_ledger(&args).map_err(CommandError::from),
        CliCommand::PrComments(args) => commands::pr_comments(&args).map_err(CommandError::from),
        CliCommand::PrReview(args) => commands::pr_review(&args).map_err(CommandError::from),
        CliCommand::CoverageGrip(args) => {
            commands::coverage_grip(&args).map_err(CommandError::from)
        }
        CliCommand::AssistantLoop(args) => {
            commands::assistant_loop(&args).map_err(CommandError::from)
        }
        CliCommand::FirstPr(args) => commands::first_pr(&args).map_err(CommandError::from),
        CliCommand::StartHere(args) => commands::start_here(&args).map_err(CommandError::from),
        CliCommand::FirstAction(args) => commands::first_action(&args).map_err(CommandError::from),
        // A blocked gate inside `reports ci-packet` keeps the Decision variant (exit 3).
        CliCommand::Reports(args) => commands::reports_command(&args),
        CliCommand::Calibrate(args) => commands::calibrate(&args).map_err(CommandError::from),
        CliCommand::Receipt(args) => commands::receipt(&args).map_err(CommandError::from),
        CliCommand::Feedback(args) => commands::feedback(&args).map_err(CommandError::from),
        // Agent typed refusals carry the Decision variant (exit code 3).
        CliCommand::Agent(args) => commands::agent(&args),
        CliCommand::Swarm(args) => commands::swarm(&args).map_err(CommandError::from),
        CliCommand::Diff(args) => commands::diff(&args).map_err(CommandError::from),
        CliCommand::Check(args) => commands::check(&args).map_err(CommandError::from),
        CliCommand::Explain(args) => commands::explain(&args).map_err(CommandError::from),
        CliCommand::Context(args) => commands::context(&args).map_err(CommandError::from),
        // Doctor completed-with-findings carries the Decision variant (exit 3, #5102).
        CliCommand::Doctor(args) => commands::doctor(&args),
        CliCommand::Capabilities(args) => commands::capabilities(&args).map_err(CommandError::from),
        CliCommand::Completions(args) => commands::completions(&args).map_err(CommandError::from),
        CliCommand::Lsp(args) => commands::lsp(&args).map_err(CommandError::from),
        CliCommand::PrSummary(args) => commands::pr_summary(&args).map_err(CommandError::from),
        CliCommand::Annotations(args) => commands::annotations(&args).map_err(CommandError::from),
        CliCommand::PrEvidence(args) => commands::pr_evidence(&args).map_err(CommandError::from),
        CliCommand::ImpactedEvidence(args) => {
            commands::impacted_evidence(&args).map_err(CommandError::from)
        }
        CliCommand::RiprPlus(args) => commands::ripr_plus(&args).map_err(CommandError::from),
        CliCommand::Cache(args) => commands::cache(&args).map_err(CommandError::from),
        CliCommand::Rerun(args) => rerun::run(&args).map_err(CommandError::from),
        CliCommand::Mcp(args) => crate::mcp::run(&args).map_err(CommandError::from),
        // Task-first façade typed outcomes carry the Decision variant (exit 3).
        CliCommand::Repair(args) => commands::repair(&args),
        CliCommand::Continue(args) => commands::continue_repair(&args),
        CliCommand::Status(args) => commands::status(&args),
    }
}

#[cfg(test)]
mod tests;
