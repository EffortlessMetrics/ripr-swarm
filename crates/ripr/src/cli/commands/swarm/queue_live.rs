include!("queue.rs");

pub(super) fn run_with_live_currentness(options: Options) -> Result<(), String> {
    ensure_command_root_noted(&options.root, "swarm queue")?;
    let contents = read_gap_ledger(&options.gap_ledger)?;
    match render_from_gap_ledger_contents_with_live_currentness(&options, &contents)? {
        Some(rendered) => {
            print!("{rendered}");
            Ok(())
        }
        None => run(options),
    }
}

fn render_from_gap_ledger_contents_with_live_currentness(
    options: &Options,
    contents: &str,
) -> Result<Option<String>, String> {
    let source =
        output::gap_decision_ledger_live::parse_gap_record_source_with_provenance_json(contents)
            .map_err(|err| {
                format!(
                    "swarm queue --gap-ledger {} is invalid: {err}; regenerate it with `ripr reports gap-ledger` or pass the ledger that command wrote",
                    options.gap_ledger.display()
                )
            })?;
    if gap_ledger_root_status(&options.root, source.root.as_deref()) != GapLedgerRootStatus::Match {
        return Ok(None);
    }

    let currentness = output::agent_seam_packets::evaluate_gap_record_source_currentness(
        output::agent_seam_packets::GapRecordSourceInput {
            root: &options.root,
            gap_ledger_path: &options.gap_ledger,
            ledger_root: source.root.as_deref(),
            source_kind: source.source_kind.as_deref(),
            records_path: source.records_path.as_deref(),
            source_identity_error: source.source_identity_error.as_deref(),
            records: &source.records,
        },
    );
    let rendered = output::agent_seam_packets::render_agent_gap_record_queue_json_with_currentness(
        &output::outcome::display_path(&options.root),
        &output::outcome::display_path(&options.gap_ledger),
        &source.records,
        &options.language,
        options.top,
        &currentness,
    )?;
    Ok(Some(rendered))
}

#[cfg(test)]
#[path = "queue_live_live_currentness_tests.rs"]
mod live_currentness_tests;
