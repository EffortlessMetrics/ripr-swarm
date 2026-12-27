#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use std::path::Path;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

#[test]
#[cfg(unix)]
fn cwd_relative_root_arg_is_relative_inside_and_absent_outside() {
    // #13790: the working directory itself is `.`, a child is its
    // relative path, and a root outside the working directory keeps the
    // caller's absolute spelling.
    let cwd = Path::new("/work/repo");
    assert_eq!(
        cwd_relative_root_arg_from(Path::new("/work/repo"), cwd),
        Some(".".to_string())
    );
    assert_eq!(
        cwd_relative_root_arg_from(Path::new("/work/repo/svc/shop"), cwd),
        Some("svc/shop".to_string())
    );
    assert_eq!(
        cwd_relative_root_arg_from(Path::new("/work/repo/my shop"), cwd),
        Some("'my shop'".to_string())
    );
    assert_eq!(
        cwd_relative_root_arg_from(Path::new("/elsewhere"), cwd),
        None
    );
    assert_eq!(
        cwd_relative_root_arg_from(Path::new("/work/repository"), cwd),
        None
    );
}

fn parsed_repair(words: &[&str]) -> Result<RepairFacadeOptions, String> {
    match parse_repair_args(&args(words))? {
        RepairFacadeCommand::Repair(options) => Ok(options),
        RepairFacadeCommand::Help => Err("expected options, got help".to_string()),
    }
}

/// #11246: `--base` is optional, carried as given, and only scopes an
/// automatic start.
#[test]
fn repair_base_is_optional_and_never_combines_with_an_item() -> Result<(), String> {
    assert_eq!(parsed_repair(&[])?.base, None);
    assert_eq!(
        parsed_repair(&["--base", "origin/dev"])?.base.as_deref(),
        Some("origin/dev")
    );
    assert!(
        matches!(parsed_repair(&["--base", " "]), Err(message) if message.contains("non-empty"))
    );
    assert!(matches!(parsed_repair(&["--base"]), Err(message) if !message.is_empty()));
    let both = parsed_repair(&["seam-a", "--base", "main"]);
    assert!(
        matches!(&both, Err(message) if message.contains("drop `--base` when naming an item")),
        "{both:?}"
    );
    Ok(())
}

/// #11111: a retry template keeps its placeholder, yet a root that quotes
/// differently in PowerShell still gets its PowerShell line; an ordinary
/// root prints only the Bash line.
#[test]
fn retry_template_translates_root_around_its_placeholder() {
    let root = crate::agent::loop_commands::shell_arg("/home/o'neil/proj");
    let mut expected = vec![format!(
        "retry: ripr continue --attempt <attempt-id> --root {root}"
    )];
    if cfg!(windows) {
        // The Windows console form is double-quoted, which PowerShell
        // reads unchanged, so no second line is printed.
        assert_eq!(root, "\"/home/o'neil/proj\"");
    } else {
        expected.push(
            "retry (PowerShell): ripr continue --attempt <attempt-id> --root '/home/o''neil/proj'"
                .to_string(),
        );
    }
    assert_eq!(
        retry_lines(&format!(
            "ripr continue --attempt <attempt-id> --root {root}"
        )),
        expected
    );
    assert_eq!(
        retry_lines("ripr repair <item-id> --root /work/proj"),
        vec!["retry: ripr repair <item-id> --root /work/proj".to_string()]
    );
}

#[test]
fn repair_parse_defaults_to_cwd_without_item() -> Result<(), String> {
    match parse_repair_args(&args(&[]))? {
        RepairFacadeCommand::Repair(options) => {
            if options.root != Path::new(".") || options.item.is_some() {
                return Err(format!("unexpected repair defaults: {options:?}"));
            }
            Ok(())
        }
        RepairFacadeCommand::Help => Err("empty args must not print help".to_string()),
    }
}

/// #8728: a bounded reason list whose total exceeds what was rendered
/// discloses the remainder and the per-gap detail route; a list at its
/// total reads unchanged.
#[test]
fn no_eligible_message_discloses_truncated_reasons() -> Result<(), String> {
    let reasons = vec![
        "repair route not ready".to_string(),
        "cross-language oracle visibility unresolved".to_string(),
        "repair target unresolved".to_string(),
    ];
    let truncated = no_eligible_seam_message(
        Path::new("."),
        None,
        crate::app::task_first::NoEligibleChange::Other,
        9,
        None,
        &reasons,
        5,
    );
    for expected in ["(and 2 more", "ripr pilot"] {
        if !truncated.contains(expected) {
            return Err(format!(
                "truncated list must disclose {expected:?}: {truncated}"
            ));
        }
    }
    let complete = no_eligible_seam_message(
        Path::new("."),
        None,
        crate::app::task_first::NoEligibleChange::Other,
        9,
        None,
        &reasons,
        3,
    );
    if complete.contains("and 2 more") {
        return Err(format!(
            "complete list must not claim a remainder: {complete}"
        ));
    }
    // #15615: an open change's remainder is more changed spots, which the
    // same-base check shows; the lead scopes "none is ready" to the change.
    let open = no_eligible_seam_message(
        Path::new("."),
        Some("main"),
        crate::app::task_first::NoEligibleChange::OpenOnChange,
        9,
        None,
        &reasons,
        5,
    );
    for expected in [
        "none is ready for an automatic repair on your changed lines.",
        "(and 2 more on your changed lines; `ripr check --root ",
        " --base main` shows the change's findings)",
    ] {
        if !open.contains(expected) {
            return Err(format!("open change must carry {expected:?}: {open}"));
        }
    }
    if open.contains("ripr pilot") {
        return Err(format!("open change remainder must not tour: {open}"));
    }
    Ok(())
}

#[test]
fn repair_parse_accepts_item_and_root_in_any_order() -> Result<(), String> {
    for argv in [
        args(&["seam-1", "--root", "proj"]),
        args(&["--root", "proj", "seam-1"]),
    ] {
        match parse_repair_args(&argv)? {
            RepairFacadeCommand::Repair(options) => {
                if options.root != Path::new("proj") || options.item.as_deref() != Some("seam-1") {
                    return Err(format!("bad repair parse: {options:?}"));
                }
            }
            RepairFacadeCommand::Help => {
                return Err("an item must not print help".to_string());
            }
        }
    }
    Ok(())
}

/// #11598: `--quiet` is accepted by all three task-first commands and
/// defaults off; a typo of it still fails closed.
#[test]
fn quiet_flag_parses_on_repair_continue_and_status() -> Result<(), String> {
    match parse_repair_args(&args(&["--quiet", "seam-a"]))? {
        RepairFacadeCommand::Repair(options) if options.quiet && options.item.is_some() => {}
        other => return Err(format!("repair --quiet lost: {other:?}")),
    }
    match parse_repair_args(&args(&["seam-a"]))? {
        RepairFacadeCommand::Repair(options) if !options.quiet => {}
        other => return Err(format!("repair must default to loud: {other:?}")),
    }
    match parse_continue_args(&args(&["--attempt", "a", "--quiet"]))? {
        ContinueFacadeCommand::Continue(options) if options.quiet => {}
        other => return Err(format!("continue --quiet lost: {other:?}")),
    }
    match parse_continue_args(&args(&[]))? {
        ContinueFacadeCommand::Continue(options) if !options.quiet => {}
        other => return Err(format!("continue must default to loud: {other:?}")),
    }
    match parse_status_args(&args(&["--quiet", "--json"]))? {
        StatusFacadeCommand::Status(options) if options.json => {}
        other => return Err(format!("status --quiet lost: {other:?}")),
    }
    match parse_repair_args(&args(&["--json", "seam-a"]))? {
        RepairFacadeCommand::Repair(options) if options.json => {}
        other => return Err(format!("repair --json lost: {other:?}")),
    }
    match parse_repair_args(&args(&["seam-a"]))? {
        RepairFacadeCommand::Repair(options) if !options.json => {}
        other => return Err(format!("repair must default to human: {other:?}")),
    }
    match parse_continue_args(&args(&["--json"]))? {
        ContinueFacadeCommand::Continue(options) if options.json => {}
        other => return Err(format!("continue --json lost: {other:?}")),
    }
    match parse_continue_args(&args(&[]))? {
        ContinueFacadeCommand::Continue(options) if !options.json => {}
        other => return Err(format!("continue must default to human: {other:?}")),
    }
    for bad in ["--quite", "--quiet=1", "--json=1"] {
        if parse_continue_args(&args(&[bad])).is_ok()
            || parse_repair_args(&args(&[bad])).is_ok()
            || parse_status_args(&args(&[bad])).is_ok()
        {
            return Err(format!("`{bad}` must stay an unknown argument"));
        }
    }
    Ok(())
}

#[test]
fn repair_parse_fails_closed() -> Result<(), String> {
    for argv in [
        args(&["one", "two"]),
        args(&[""]),
        args(&["   "]),
        args(&["--phase", "before"]),
        args(&["--root"]),
        args(&["--attempt", "id"]),
    ] {
        if parse_repair_args(&argv).is_ok() {
            return Err(format!("repair accepted {argv:?}"));
        }
    }
    for argv in [args(&["--help"]), args(&["-h"])] {
        if parse_repair_args(&argv)? != RepairFacadeCommand::Help {
            return Err(format!("{argv:?} must print help"));
        }
    }
    Ok(())
}

#[test]
fn continue_parse_handles_identity_and_help() -> Result<(), String> {
    match parse_continue_args(&args(&["--attempt", "id-1", "--root", "proj"]))? {
        ContinueFacadeCommand::Continue(options) => {
            if options.root != Path::new("proj") || options.attempt_id.as_deref() != Some("id-1") {
                return Err(format!("bad continue parse: {options:?}"));
            }
        }
        ContinueFacadeCommand::Help => return Err("flags must not print help".to_string()),
    }
    match parse_continue_args(&args(&[]))? {
        ContinueFacadeCommand::Continue(options) => {
            if options.root != Path::new(".") || options.attempt_id.is_some() {
                return Err(format!("unexpected continue defaults: {options:?}"));
            }
        }
        ContinueFacadeCommand::Help => {
            return Err("empty args must not print help".to_string());
        }
    }
    for argv in [args(&["--help"]), args(&["-h"])] {
        if parse_continue_args(&argv)? != ContinueFacadeCommand::Help {
            return Err(format!("{argv:?} must print help"));
        }
    }
    for argv in [
        args(&["positional"]),
        args(&["--attempt"]),
        args(&["--attempt", "  "]),
        args(&["--json=1"]),
    ] {
        if parse_continue_args(&argv).is_ok() {
            return Err(format!("continue accepted {argv:?}"));
        }
    }
    Ok(())
}

#[test]
fn status_parse_handles_identity_json_and_help() -> Result<(), String> {
    match parse_status_args(&args(&["--attempt", "id-1", "--json"]))? {
        StatusFacadeCommand::Status(options) => {
            if !options.json || options.attempt_id.as_deref() != Some("id-1") {
                return Err(format!("bad status parse: {options:?}"));
            }
        }
        StatusFacadeCommand::Help => return Err("flags must not print help".to_string()),
    }
    for argv in [args(&["--help"]), args(&["-h"])] {
        if parse_status_args(&argv)? != StatusFacadeCommand::Help {
            return Err(format!("{argv:?} must print help"));
        }
    }
    for argv in [
        args(&["positional"]),
        args(&["--attempt"]),
        args(&["--store", "x"]),
    ] {
        if parse_status_args(&argv).is_ok() {
            return Err(format!("status accepted {argv:?}"));
        }
    }
    Ok(())
}

#[test]
fn facade_help_bodies_document_their_exact_surface() -> Result<(), String> {
    for (body, usage, flags) in [
        (
            REPAIR_HELP,
            "Usage: ripr repair [<item>] [--root PATH] [--base REF] [--json] [--quiet]",
            &["--root", "--base", "--json", "--quiet"][..],
        ),
        (
            CONTINUE_HELP,
            "Usage: ripr continue [--attempt ID] [--root PATH] [--json] [--quiet]",
            &["--attempt", "--root", "--json", "--quiet"][..],
        ),
        (
            STATUS_HELP,
            "Usage: ripr status [--attempt ID] [--root PATH] [--json] [--quiet]",
            &["--attempt", "--root", "--json", "--quiet"][..],
        ),
    ] {
        if !body.contains(usage) {
            return Err(format!("help body lost its usage line: {usage}"));
        }
        for flag in flags {
            if !body.contains(flag) {
                return Err(format!("help body lost {flag}"));
            }
        }
    }
    Ok(())
}

/// Control 12 (catalog half): the façade rows are ordinary public and
/// canonical; the agent spellings stay supported as advanced routes.
#[test]
fn facade_rows_are_the_ordinary_public_repair_route() -> Result<(), String> {
    use crate::cli::command_catalog::{CommandClass, CommandRelation, DiscoveryPosture, catalog};
    for path in ["repair", "continue", "status"] {
        let Some(entry) = catalog().iter().find(|entry| entry.path == path) else {
            return Err(format!("catalog lost {path:?}"));
        };
        if entry.class != CommandClass::Public
            || entry.discovery != DiscoveryPosture::OrdinaryPublic
            || entry.relation != CommandRelation::Canonical
        {
            return Err(format!(
                "{path:?} must be public/ordinary/canonical, got {:?}/{:?}/{:?}",
                entry.class, entry.discovery, entry.relation
            ));
        }
    }
    for path in ["agent repair", "agent status"] {
        let Some(entry) = catalog().iter().find(|entry| entry.path == path) else {
            return Err(format!("catalog lost {path:?}"));
        };
        if entry.class != CommandClass::Advanced
            || entry.discovery != DiscoveryPosture::Advanced
            || entry.relation != CommandRelation::Canonical
        {
            return Err(format!(
                "{path:?} must stay supported as an advanced route, got {:?}/{:?}/{:?}",
                entry.class, entry.discovery, entry.relation
            ));
        }
    }
    Ok(())
}

/// Control 12 (routing half): no ordinary-public row may recommend an
/// internal phase command as the ordinary next step. The `agent` family
/// index is exempt: it is the advanced surface's own table of contents,
/// so its internal routes are coherent.
#[test]
fn ordinary_rows_never_route_to_the_advanced_repair_spellings() -> Result<(), String> {
    use crate::cli::command_catalog::{DiscoveryPosture, catalog};
    use crate::cli::command_metadata::metadata;
    for row in metadata() {
        let Some(entry) = catalog().iter().find(|entry| entry.id == row.id) else {
            continue;
        };
        if entry.discovery != DiscoveryPosture::OrdinaryPublic || entry.path == "agent" {
            continue;
        }
        let mut routed = vec![row.example];
        routed.extend(row.next_routes.iter().copied());
        for route in routed {
            if route.contains("agent repair") || route.contains("agent status") {
                return Err(format!(
                    "ordinary row {} routes to the advanced spelling: {route:?}",
                    row.id
                ));
            }
        }
    }
    Ok(())
}

/// Control 12 (workflow half): the repair workflow starts at the façade
/// and keeps the agent spellings as advanced alternatives.
#[test]
fn repair_workflow_starts_at_the_facade() -> Result<(), String> {
    use crate::cli::workflow_catalog::workflow_catalog;
    let Some(row) = workflow_catalog().iter().find(|row| row.id == "repair-gap") else {
        return Err("workflow catalog lost repair-gap".to_string());
    };
    if row.first_command != "cmd:repair" {
        return Err(format!(
            "repair-gap must start at cmd:repair, got {:?}",
            row.first_command
        ));
    }
    for expected in ["cmd:agent.repair", "cmd:agent.status"] {
        if !row.advanced_alternatives.contains(&expected) {
            return Err(format!(
                "repair-gap lost the advanced alternative {expected}"
            ));
        }
    }
    Ok(())
}

/// Review repair (#7032): a trust-bound awaiting attempt names the
/// exact advanced spelling, since `continue` cannot supply edit
/// authorization. The unbound rows keep their legacy text, and a
/// trust-bound store never reads as empty or awaiting-free.
#[test]
fn none_available_detail_names_the_trust_bound_route() -> Result<(), String> {
    if none_available_detail(0, 0, 0, "ROOT") != "no attempts recorded" {
        return Err("empty detail must keep its legacy text".to_string());
    }
    if none_available_detail(1, 2, 0, "ROOT") != "1 prepared and 2 terminal, none awaiting" {
        return Err("unbound detail must keep its legacy text".to_string());
    }
    for (prepared, terminal, trust_bound) in [(0, 0, 1), (0, 0, 2), (1, 0, 1), (0, 2, 1)] {
        let detail = none_available_detail(prepared, terminal, trust_bound, "ROOT");
        if detail.contains("no attempts recorded") {
            return Err(format!(
                "a store with {trust_bound} trust-bound rows is not empty:\n{detail}"
            ));
        }
        if trust_bound > 0 && prepared + terminal > 0 && detail.contains("none awaiting") {
            return Err(format!(
                "the awaiting trust-bound rows contradict \"none awaiting\":\n{detail}"
            ));
        }
    }
    let detail = none_available_detail(0, 0, 1, "ROOT");
    for expected in [
        "1 awaiting attempt requires edit authorization",
        "ripr agent repair --attempt <id> --phase after --edit-authorized --edit-authority <identity> --root ROOT",
        "ripr status --root ROOT",
    ] {
        if !detail.contains(expected) {
            return Err(format!(
                "trust-bound detail must carry {expected:?}:\n{detail}"
            ));
        }
    }
    let mixed = none_available_detail(1, 2, 1, "ROOT");
    for expected in ["1 prepared and 2 terminal", "1 awaiting attempt requires"] {
        if !mixed.contains(expected) {
            return Err(format!("mixed detail must carry {expected:?}:\n{mixed}"));
        }
    }
    let plural = none_available_detail(0, 0, 2, "ROOT");
    if !plural.contains("2 awaiting attempts require edit authorization") {
        return Err(format!("trust-bound detail must pluralize:\n{plural}"));
    }
    Ok(())
}

/// #11111 burn-down: the closing step follows what the outcome says
/// about the change, so an exposed change is not sent to look for a gap.
#[test]
fn no_eligible_closing_step_follows_the_change() -> Result<(), String> {
    use crate::app::task_first::NoEligibleChange;
    let root = Path::new("/ripr-task-first-root");
    let reasons = ["the code at src/lib.rs:2 `x`: existing tests already check it".to_string()];
    let checked = no_eligible_seam_message(
        root,
        None,
        NoEligibleChange::AlreadyChecked,
        1,
        None,
        &reasons,
        1,
    );
    let no_code = no_eligible_seam_message(
        root,
        None,
        NoEligibleChange::NoRepairableCode,
        1,
        None,
        &reasons,
        1,
    );
    let other = no_eligible_seam_message(root, None, NoEligibleChange::Other, 1, None, &reasons, 1);
    if !checked.contains("Nothing to do for this change") || checked.contains("names a gap in it") {
        return Err(format!("already-checked tail: {checked}"));
    }
    if !no_code.contains("Next: write a test for this change by hand")
        || no_code.contains("names a gap in it")
    {
        return Err(format!("no-repairable-code tail: {no_code}"));
    }
    if !other.contains("names a gap in it to test by hand") {
        return Err(format!("generic tail: {other}"));
    }
    // The closing check carries the base this run used; without one it
    // names none.
    let based = no_eligible_seam_message(
        root,
        Some("origin/release"),
        NoEligibleChange::AlreadyChecked,
        1,
        None,
        &reasons,
        1,
    );
    if !based.contains("--base origin/release` reports the same") || checked.contains("--base") {
        return Err(format!("the closing check must keep the base: {based}"));
    }
    // No seams at all, but a readable change on lines with no
    // repairable code: the lead and a hand-written test, not the
    // repository-seam route.
    let lead = ["your changed lines (src/lib.rs:2) touch no code ripr can start a repair on, the same as `ripr check`".to_string()];
    let zero = no_eligible_seam_message(
        root,
        Some("main"),
        NoEligibleChange::NoRepairableCode,
        0,
        None,
        &lead,
        1,
    );
    if !zero.starts_with("no gaps visible under ")
        || !zero.contains("touch no code ripr can start a repair on")
        || !zero.contains("write a test for this change by hand")
        || !zero.contains("--base main`")
        || zero.contains("does not reuse the diff")
    {
        return Err(format!("zero seams with a change: {zero}"));
    }
    Ok(())
}

/// The no-eligible message separates the zero-seam setup outcome from
/// the limitation outcome, pluralizes the noun, and carries the named
/// reasons only when there are some.
#[test]
fn open_on_change_closes_on_the_reasons_not_the_repository_tour() -> Result<(), String> {
    use crate::app::task_first::NoEligibleChange;
    let root = Path::new("/ripr-task-first-root");
    let reasons = ["the code at src/lib.rs:2 `x`: repair route not ready".to_string()];
    let open = no_eligible_seam_message(
        root,
        None,
        NoEligibleChange::OpenOnChange,
        2,
        None,
        &reasons,
        1,
    );
    let other = no_eligible_seam_message(root, None, NoEligibleChange::Other, 2, None, &reasons, 1);
    let checked = no_eligible_seam_message(
        root,
        None,
        NoEligibleChange::AlreadyChecked,
        2,
        None,
        &reasons,
        1,
    );
    if !open.contains("Next: each changed spot below says what it still needs; write that test by hand (`ripr check --root ")
        || open.contains("explores the whole repository")
        || !open.contains("\n  - the code at src/lib.rs:2")
    {
        return Err(format!("OpenOnChange wording:\n{open}"));
    }
    if !other.contains("explores the whole repository") || other.contains("each changed spot below")
    {
        return Err(format!("Other keeps the repository route:\n{other}"));
    }
    if !checked.contains("Nothing to do for this change")
        || checked.contains("each changed spot below")
    {
        return Err(format!("AlreadyChecked keeps nothing-to-do:\n{checked}"));
    }
    Ok(())
}

/// #20589: `continue` leaves the reasons out, so the lead itself must not claim
/// more than the change it was decided on, and nothing may point below it.
#[test]
fn no_eligible_seam_message_without_reasons_stays_on_the_change() {
    use crate::app::task_first::NoEligibleChange;
    let bare =
        |change| no_eligible_seam_message(std::path::Path::new("."), None, change, 2, None, &[], 0);
    for change in [
        NoEligibleChange::AlreadyChecked,
        NoEligibleChange::NoRepairableCode,
        NoEligibleChange::OpenOnChange,
    ] {
        let text = bare(change);
        assert!(
            text.contains("none is ready for an automatic repair on your changed lines. "),
            "{text}"
        );
        assert!(!text.contains("below") && !text.contains("Why:"), "{text}");
        // Only the listing knows which changed spots are open and whether one
        // starts by its ID, so an open change does not say "by hand" for all.
        assert_eq!(
            change == NoEligibleChange::OpenOnChange,
            text.contains("Next: run `ripr repair --root ") && !text.contains("by hand"),
            "{text}"
        );
    }
    let whole_repository = bare(NoEligibleChange::Other);
    assert!(
        whole_repository.contains("none is ready for an automatic repair. "),
        "{whole_repository}"
    );
}

#[test]
fn no_eligible_seam_message_separates_setup_from_limitation() -> Result<(), String> {
    let root = Path::new("/ripr-task-first-root");
    let setup = no_eligible_seam_message(
        root,
        None,
        crate::app::task_first::NoEligibleChange::Other,
        0,
        None,
        &["unscoped note".to_string()],
        1,
    );
    if !setup.starts_with("no gaps visible under ")
        || setup.contains("automatic repair")
        || !setup.contains(" (unscoped note); ")
        || !setup.contains("`ripr pilot --root ")
    {
        return Err(format!("zero seams must be the setup outcome:\n{setup}"));
    }
    let one = no_eligible_seam_message(
        root,
        None,
        crate::app::task_first::NoEligibleChange::Other,
        1,
        None,
        &[],
        0,
    );
    if !one.starts_with("ripr found 1 spot in the code under ") || one.contains("spots in") {
        return Err(format!("one seam must be singular:\n{one}"));
    }
    if one.contains("Why:") || one.contains('\n') {
        return Err(format!("no reasons must print no reason list:\n{one}"));
    }
    let several = no_eligible_seam_message(
        root,
        None,
        crate::app::task_first::NoEligibleChange::Other,
        3,
        None,
        &[
            "repair route not ready".to_string(),
            "configured off".to_string(),
        ],
        2,
    );
    for expected in [
        "ripr found 3 spots in the code under ",
        "none is ready for an automatic repair. Next:",
        "\n  - repair route not ready\n  - configured off",
        "`ripr check --root ",
    ] {
        if !several.contains(expected) {
            return Err(format!("limitation must carry {expected:?}:\n{several}"));
        }
    }
    // #11883: next step on the first line, then `Why:` and one indented
    // bullet per reason.
    let lines: Vec<&str> = several.lines().collect();
    if lines.len() != 4
        || !lines[0].contains("Next:")
        || lines[1] != "Why:"
        || lines[2] != "  - repair route not ready"
        || lines[3] != "  - configured off"
    {
        return Err(format!("layout must be next step then bullets:\n{several}"));
    }
    // A bounded reason list discloses the omitted remainder (#8728).
    let bounded = no_eligible_seam_message(
        root,
        None,
        crate::app::task_first::NoEligibleChange::Other,
        5,
        None,
        &["repair route not ready".to_string()],
        4,
    );
    if !bounded
        .lines()
        .last()
        .is_some_and(|l| l.starts_with("  (and 3 more; run `ripr pilot --root "))
        || !bounded.contains("\n  (and 3 more; run `ripr pilot --root ")
    {
        return Err(format!(
            "bounded reasons must disclose the rest:\n{bounded}"
        ));
    }
    Ok(())
}

/// The count-only branches of the none-available detail, plus the
/// `; ` join when a trust-bound row accompanies the counts.
#[test]
fn none_available_detail_counts_unbound_attempts() -> Result<(), String> {
    for (prepared, terminal, expected) in [
        (2, 0, "2 prepared, none awaiting"),
        (0, 3, "3 terminal, none awaiting"),
    ] {
        let detail = none_available_detail(prepared, terminal, 0, "ROOT");
        if detail != expected {
            return Err(format!("expected {expected:?}, got {detail:?}"));
        }
    }
    let with_bound = none_available_detail(2, 0, 1, "ROOT");
    if !with_bound.starts_with("2 prepared; 1 awaiting attempt requires") {
        return Err(format!(
            "prepared + bound must join with `; `:\n{with_bound}"
        ));
    }
    let terminal_bound = none_available_detail(0, 3, 1, "ROOT");
    if !terminal_bound.starts_with("3 terminal; 1 awaiting attempt requires") {
        return Err(format!(
            "terminal + bound must join with `; `:\n{terminal_bound}"
        ));
    }
    Ok(())
}

/// Owns a temp test root so a mid-test failure cleans up instead of
/// leaking the directory; mirrors the app-level facade guard.
struct TempRootGuard {
    root: std::path::PathBuf,
}

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Review repair (#7032, post-start card refusal): the façade composes
/// its stdout from `drive_before_phase_deferring_stdout` plus
/// `agent_card_stdout`, printing only when both succeed. This control
/// drives that exact composition against a real fixture: a card
/// refusal after publication surfaces as a typed decision naming the
/// seam, the held document was never printed, and the attempt stays
/// inspectable in the store. A card failure cannot be injected from
/// outside one process, so the composition — not a spawned CLI — is
/// what is under test here; the refusal message and the store facts
/// are pinned end to end by the facade integration suite.
#[test]
fn facade_holds_stdout_until_the_card_renders() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    const FIXTURE_CARGO_TOML: &str = "[package]\nname = \"boundary_gap_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"boundary_gap_fixture\"\npath = \"src/lib.rs\"\n";
    const FIXTURE_LIB: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
    const FIXTURE_WEAK_TEST: &str = "use boundary_gap_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";
    // The boundary fixture's stable seam identity.
    const FIXTURE_SEAM: &str = "67fc764ba37d77bd";

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-task-first-card-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create src failed: {error}"))?;
    std::fs::create_dir_all(root.join("tests"))
        .map_err(|error| format!("create tests failed: {error}"))?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML)
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
    std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB)
        .map_err(|error| format!("write lib.rs failed: {error}"))?;
    std::fs::write(root.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
        .map_err(|error| format!("write pricing.rs failed: {error}"))?;
    let root = root
        .canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
    let _guard = TempRootGuard { root: root.clone() };
    run_git(&root, &["init"])?;
    // Ordinary Rust repair fixtures meet the build-output precondition
    // through the local Git exclude, like the facade integration suite.
    std::fs::write(root.join(".git/info/exclude"), "/target/\n")
        .map_err(|error| format!("write git exclude: {error}"))?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    run_git(&root, &["config", "core.autocrlf", "false"])?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "fixture"])?;

    // The start holds its document: it comes back as a value, so
    // nothing reaches stdout before the card has rendered.
    let (attempt_id, before_stdout) = crate::cli::drive_before_phase_deferring_stdout(
        facade_before_options(&root, FIXTURE_SEAM, None, false, false),
    )
    .map_err(|error| error.to_string())?;
    if before_stdout.trim().is_empty() {
        return Err("the held before-phase stdout must not be empty".to_string());
    }
    if !before_stdout.contains("Next, after the test edit:") {
        return Err(format!(
            "the held stdout must carry the after-step pointer:\n{before_stdout}"
        ));
    }
    let attempts_in_store = || -> Result<usize, String> {
        Ok(crate::app::repair_attempt::inventory_repair_attempts_from(&root, None)?.len())
    };
    if attempts_in_store()? != 1 {
        return Err("the start must publish exactly one attempt".to_string());
    }

    // Remove the seam from the live tree, so the card's fresh
    // inventory no longer finds it: a refusal after publication, the
    // window the façade must survive with stdout empty.
    std::fs::write(root.join("src/lib.rs"), "// no public behavior yet\n")
        .map_err(|error| format!("rewrite lib.rs failed: {error}"))?;
    match crate::cli::commands::agent_card::agent_card_stdout(AgentCardOptions {
        root: root.clone(),
        root_explicit: true,
        seam_id: FIXTURE_SEAM.to_string(),
        base: None,
        json: false,
    }) {
        Ok(_) => return Err("a vanished seam must refuse the card".to_string()),
        Err(error) => {
            if error.exit_code() != crate::cli::EXIT_DECISION_OR_REFUSAL {
                return Err(format!(
                    "the post-publication card refusal must be a typed decision, got exit {}: {error}",
                    error.exit_code()
                ));
            }
            if !error.message().contains(FIXTURE_SEAM) {
                return Err(format!("the card refusal must name the seam:\n{error}"));
            }
        }
    }
    if attempts_in_store()? != 1 {
        return Err("a refused card must retain the started attempt".to_string());
    }
    let named = crate::app::task_first::card_after_publish_message(
        &attempt_id,
        FIXTURE_SEAM,
        "ROOT",
        "card refused",
    );
    if !named.contains(&attempt_id) {
        return Err("the refusal message must name the started attempt".to_string());
    }
    Ok(())
}
