//! Current repository guides must agree with the candidate's rendered help.
//! The source-checkout audits also cover the lockstep crate publication guide.

#[path = "../../crates/ripr/tests/common/help_contract.rs"]
mod help_contract;
#[path = "common/ripr_help.rs"]
mod ripr_help;
use help_contract::{assert_contains, normalized, undocumented_doc_flags};
use ripr_help::{rendered_help, run_ripr};

const COMMAND_HIERARCHY_DOC: &str = include_str!("../../docs/COMMAND_HIERARCHY.md");
const ROOT_README: &str = include_str!("../../README.md");
const QUICKSTART_DOC: &str = include_str!("../../docs/QUICKSTART.md");
const WHY_RIPR_DOC: &str = include_str!("../../docs/WHY_RIPR.md");
const BOUNDARY_GAP_HUMAN: &str = include_str!("../../fixtures/boundary_gap/expected/human.txt");
const EXIT_CODES_DOC: &str = include_str!("../../docs/EXIT_CODES.md");
const FIRST_RUN_REPORT_TEMPLATE: &str =
    include_str!("../../.github/ISSUE_TEMPLATE/first_run_report.yml");
const WRONG_VERDICT_TEMPLATE: &str = include_str!("../../.github/ISSUE_TEMPLATE/wrong_verdict.yml");

/// The templates live in this repo. GitHub ignores an unknown `template=`
/// query, so sending readers to EffortlessMetrics/ripr opens a blank form.
const SWARM_FIRST_RUN_REPORT: &str =
    "https://github.com/EffortlessMetrics/ripr-swarm/issues/new?template=first_run_report.yml";
const SWARM_WRONG_VERDICT: &str =
    "https://github.com/EffortlessMetrics/ripr-swarm/issues/new?template=wrong_verdict.yml";
const RIPR_FIRST_RUN_REPORT: &str =
    "https://github.com/EffortlessMetrics/ripr/issues/new?template=first_run_report.yml";
const RIPR_WRONG_VERDICT: &str =
    "https://github.com/EffortlessMetrics/ripr/issues/new?template=wrong_verdict.yml";

/// User-facing guides whose `ripr ...` commands a reader or agent copies.
/// Internal specs, plans, and handoffs are historical records and stay out.
const PUBLIC_COMMAND_DOCS: &[(&str, &str)] = &[
    ("README.md", ROOT_README),
    (
        "crates/ripr/README.md",
        include_str!("../../crates/ripr/README.md"),
    ),
    (
        "editors/vscode/README.md",
        include_str!("../../editors/vscode/README.md"),
    ),
    ("docs/QUICKSTART.md", QUICKSTART_DOC),
    ("docs/WHY_RIPR.md", WHY_RIPR_DOC),
    ("docs/COMMAND_HIERARCHY.md", COMMAND_HIERARCHY_DOC),
    ("docs/EXIT_CODES.md", EXIT_CODES_DOC),
    (
        "docs/LLM_OPERATOR_GUIDE.md",
        include_str!("../../docs/LLM_OPERATOR_GUIDE.md"),
    ),
    (
        "docs/FIRST_PR_WORKFLOW.md",
        include_str!("../../docs/FIRST_PR_WORKFLOW.md"),
    ),
    (
        "docs/CONFIGURATION.md",
        include_str!("../../docs/CONFIGURATION.md"),
    ),
    (
        "docs/AGENT_WORKFLOWS.md",
        include_str!("../../docs/AGENT_WORKFLOWS.md"),
    ),
    (
        "docs/TARGETED_TEST_WORKFLOW.md",
        include_str!("../../docs/TARGETED_TEST_WORKFLOW.md"),
    ),
    (
        "docs/interop/mcp.md",
        include_str!("../../docs/interop/mcp.md"),
    ),
    (
        "docs/interop/neovim-lsp.md",
        include_str!("../../docs/interop/neovim-lsp.md"),
    ),
    (
        "docs/interop/other-editors-lsp.md",
        include_str!("../../docs/interop/other-editors-lsp.md"),
    ),
    (
        "docs/releases/0.11.0-release-notes.md",
        include_str!("../../docs/releases/0.11.0-release-notes.md"),
    ),
];

/// The C2 `cmd:feedback.record` example in
/// `crates/ripr/src/cli/command_metadata.rs`. Bare `ripr feedback record`
/// always refuses without `--snapshot` and `--reason`.
const FEEDBACK_RECORD_EXAMPLE: &str = "ripr feedback record --snapshot ID --reason CODE";

/// Validate the command cell of each task row, not mentions elsewhere in the
/// document. The result prose can change without changing the command's job.
fn assert_doc_command_routes(doc: &str) -> Result<(), String> {
    for (task, expected) in [
        ("Inspect one change", "ripr check"),
        ("Explore the repository", "ripr pilot --root ."),
        ("Repair a selected Rust gap", "ripr repair"),
        ("Resume a repair", "ripr status --root ."),
        ("Compose PR evidence", "ripr first-pr"),
        ("Add advisory CI", "ripr init --ci github"),
        ("Diagnose setup", "ripr doctor"),
        ("Record result usefulness", FEEDBACK_RECORD_EXAMPLE),
    ] {
        let mut matches = doc.lines().filter_map(|line| {
            let mut cells = line.trim().strip_prefix('|')?.split('|');
            let role = cells.next()?.trim();
            let command = cells.next()?.trim();
            let result = cells.next()?.trim();
            (role == task && !result.is_empty()).then_some(command)
        });
        let cell = matches
            .next()
            .ok_or_else(|| format!("command guide lost task row `{task}`"))?;
        if matches.next().is_some() {
            return Err(format!(
                "command guide has duplicate task rows for `{task}`"
            ));
        }
        let correct_command = cell
            .split('`')
            .skip(1)
            .step_by(2)
            .any(|span| normalized(span) == expected);
        if !correct_command {
            return Err(format!("task `{task}` must route to `{expected}`"));
        }
    }
    Ok(())
}

fn first_bash_block(doc: &str) -> Result<String, String> {
    let (_, after) = doc
        .split_once("```bash")
        .ok_or_else(|| "document has no Bash example".to_string())?;
    let (body, _) = after
        .split_once("```")
        .ok_or_else(|| "Bash example has no closing fence".to_string())?;
    Ok(normalized(body))
}

fn doc_section(doc: &str, heading: &str) -> Result<String, String> {
    let lf = doc.replace("\r\n", "\n");
    let marker = format!("\n{heading}\n");
    let (_, after) = lf
        .split_once(&marker)
        .ok_or_else(|| format!("document lost linked section `{heading}`"))?;
    after
        .split("\n## ")
        .next()
        .map(str::to_string)
        .ok_or_else(|| format!("document has no content for `{heading}`"))
}

const README_ARCHIVE_CHECK: &str = " && ./ripr-bin/ripr check";

fn readme_first_run_checks_installed_archive(block: &str) -> bool {
    block.contains("sha256sum -c") && block.ends_with(README_ARCHIVE_CHECK)
}

/// Keep task ownership and executable entry points aligned without pinning
/// editorial prose.
#[test]
fn docs_keep_the_canonical_role_vocabulary() -> Result<(), String> {
    assert_doc_command_routes(COMMAND_HIERARCHY_DOC)?;
    // The lead install is the checksummed prebuilt archive (no Rust toolchain,
    // #5311); `cargo install ripr` is the documented compile-from-source
    // alternative below it. The block must verify the download and end by
    // inspecting a change.
    let first_run = first_bash_block(ROOT_README)?;
    if !readme_first_run_checks_installed_archive(&first_run) {
        return Err(
            "README first run must verify the archive and inspect a change with the extracted ripr"
                .to_string(),
        );
    }
    for target in [
        "docs/QUICKSTART.md#cli-first-hour",
        "docs/QUICKSTART.md#agent-or-reviewer-first-hour",
        "docs/QUICKSTART.md#vs-code-first-hour",
        "docs/QUICKSTART.md#ci-first-hour",
        "docs/COMMAND_HIERARCHY.md",
    ] {
        assert_contains("README task navigation", ROOT_README, target)?;
    }
    for (heading, command) in [
        ("## CLI First Hour", "ripr check"),
        ("## CI First Hour", "ripr init --ci github"),
        ("## Agent Or Reviewer First Hour", "ripr pilot --root ."),
    ] {
        let section = doc_section(QUICKSTART_DOC, heading)?;
        if first_bash_block(&section)? != command {
            return Err(format!(
                "Quickstart `{heading}` must start with `{command}`"
            ));
        }
    }
    let repair = doc_section(QUICKSTART_DOC, "## Agent Or Reviewer First Hour")?;
    for target in [
        "--phase before",
        "--attempt",
        "--phase after",
        "ripr agent status --root .",
        "REPAIR_ATTEMPT.md#governed-python-sequence",
    ] {
        assert_contains("Quickstart repair continuation", &repair, target)?;
    }
    Ok(())
}

/// Both docs say the release has macOS archives, and stock macOS has `shasum`
/// but no `sha256sum`. A verify step that only names `sha256sum` fails there
/// before extraction, so the copy-paste block must keep the `shasum` fallback
/// and the docs must name the macOS target triples.
#[test]
fn prebuilt_install_block_verifies_on_macos() -> Result<(), String> {
    for (name, doc) in [
        ("README.md", ROOT_README),
        ("docs/QUICKSTART.md", QUICKSTART_DOC),
    ] {
        let block = first_bash_block(doc)?;
        assert_contains(name, &block, "sha256sum -c - || shasum -a 256 -c -")?;
        let flat = doc.replace('\n', " ");
        for triple in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
            assert_contains(name, &flat, triple)?;
        }
    }
    Ok(())
}

/// The macOS archives are unsigned. Browser, AirDrop or mail downloads are
/// quarantined and Gatekeeper blocks the binary. The Installation section of
/// the Quickstart owns that explanation (the `xattr` remedy paired with the
/// checksum condition, and the claim that command-line downloads are normally
/// not quarantined); the README stays short and must point at it.
fn readme_points_at_installation(readme: &str) -> bool {
    let flat = normalized(readme);
    flat.split(". ").any(|sentence| {
        sentence.contains("Gatekeeper") && sentence.contains("(docs/QUICKSTART.md#installation)")
    })
}

#[test]
fn install_docs_explain_macos_gatekeeper_quarantine() -> Result<(), String> {
    if !readme_points_at_installation(ROOT_README) {
        return Err(
            "README.md must have one sentence naming Gatekeeper and linking (docs/QUICKSTART.md#installation)"
                .to_string(),
        );
    }
    let without_link = ROOT_README.replace("(docs/QUICKSTART.md#installation)", "");
    if readme_points_at_installation(&without_link) {
        return Err("README Gatekeeper pointer negative control kept passing".to_string());
    }
    let name = "docs/QUICKSTART.md Installation";
    let installation = doc_section(QUICKSTART_DOC, "## Installation")?;
    let flat = installation
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for needle in [
        "not signed or notarized",
        "Gatekeeper",
        "normally carries no quarantine attribute",
        "xattr -d com.apple.quarantine",
        "whose `.sha256` matched",
    ] {
        assert_contains(name, &flat, needle)?;
    }
    let paired = match (
        flat.find("xattr -d com.apple.quarantine"),
        flat.find("whose `.sha256` matched"),
    ) {
        (Some(remedy), Some(check)) => remedy < check,
        _ => false,
    };
    if !paired {
        return Err(format!(
            "{name} must pair the xattr remedy with the checksum condition"
        ));
    }
    let removed = flat.replace("xattr -d com.apple.quarantine", "");
    if assert_contains(name, &removed, "xattr -d com.apple.quarantine").is_ok() {
        return Err(format!("{name} negative control kept the xattr remedy"));
    }
    Ok(())
}

/// #2930 drift rule: the discovery chain (#4873, #4962, #4965, #4971) shipped
/// after #2931 closed the original prose-alignment claim, so the hierarchy
/// guide must name the landed discovery surfaces in its drift rule and its
/// help row, and must not keep deferring them to #1613 as future work.
#[test]
fn hierarchy_doc_points_at_landed_discovery_surfaces() -> Result<(), String> {
    let drift_rule = doc_section(COMMAND_HIERARCHY_DOC, "## Drift rule")?;
    for needle in ["RIPR-SPEC-0187", "RIPR-SPEC-0189", "RIPR-SPEC-0190"] {
        assert_contains("docs/COMMAND_HIERARCHY.md drift rule", &drift_rule, needle)?;
    }
    if drift_rule.contains("remain tracked") {
        return Err(
            "docs/COMMAND_HIERARCHY.md drift rule still defers shipped discovery surfaces as future work"
                .to_string(),
        );
    }
    let help_row = COMMAND_HIERARCHY_DOC
        .lines()
        .find(|line| line.contains("Read detailed help"))
        .ok_or_else(|| "command guide lost task row `Read detailed help`".to_string())?;
    assert_contains(
        "docs/COMMAND_HIERARCHY.md help row",
        help_row,
        "ripr help workflow",
    )?;
    Ok(())
}

#[test]
fn doc_routes_allow_editorial_rewording_and_table_spacing() -> Result<(), String> {
    let reworded = COMMAND_HIERARCHY_DOC
        .replace(
            "Static findings, or an explicit no-action or limited result.",
            "Findings for the selected change, with any limits disclosed.",
        )
        .replace("| Inspect one change |", "|   Inspect one change   |")
        .replace("`ripr check`", "`ripr   check`")
        .replace('\n', "\r\n");
    assert_doc_command_routes(&reworded)?;
    if first_bash_block("```bash\r\nripr   check\r\n```\r\n")? != "ripr check" {
        return Err("first-run matching must allow whitespace changes".to_string());
    }
    Ok(())
}

#[test]
fn doc_routes_reject_missing_wrong_and_duplicate_tasks() -> Result<(), String> {
    let missing = COMMAND_HIERARCHY_DOC
        .lines()
        .filter(|line| !line.starts_with("| Inspect one change |"))
        .collect::<Vec<_>>()
        .join("\n");
    let wrong = COMMAND_HIERARCHY_DOC.replace(
        "| Inspect one change | `ripr check` |",
        "| Inspect one change | `ripr pilot` |",
    );
    let duplicate =
        format!("{COMMAND_HIERARCHY_DOC}\n| Inspect one change | `ripr check` | Duplicate. |\n");
    let bare_feedback = COMMAND_HIERARCHY_DOC.replace(
        &format!("`{FEEDBACK_RECORD_EXAMPLE}`"),
        "`ripr feedback record`",
    );
    for (case, changed) in [
        ("missing", missing),
        ("wrong", wrong),
        ("duplicate", duplicate),
        ("bare-feedback", bare_feedback),
    ] {
        if assert_doc_command_routes(&changed).is_ok() {
            return Err(format!("doc route guard accepted the {case} task mutation"));
        }
    }
    Ok(())
}

/// Keep the hierarchy task row on the same spelling the typed catalog example
/// already ships. A docs-only re-pin of the refusing bare command must fail.
#[test]
fn hierarchy_feedback_record_row_matches_the_c2_example() -> Result<(), String> {
    const COMMAND_METADATA: &str = include_str!("../../crates/ripr/src/cli/command_metadata.rs");
    let example_field = format!("example: \"{FEEDBACK_RECORD_EXAMPLE}\"");
    if !COMMAND_METADATA.contains(&example_field) {
        return Err(format!(
            "command_metadata.rs lost the C2 example `{FEEDBACK_RECORD_EXAMPLE}`"
        ));
    }
    assert_doc_command_routes(COMMAND_HIERARCHY_DOC)?;
    Ok(())
}

/// Live default-help dispatch, not the HELP constant: `ripr`, `--help`, `-h`,
/// and `help` must share one unqualified first-run command.
fn canonical_first_run_command(help: &str) -> Result<String, String> {
    let lf = help.replace("\r\n", "\n");
    let Some((_, after)) = lf.split_once("Try this first:\n") else {
        return Err("default help lost its first-run section".to_string());
    };
    let section = after.split("\n\n").next().unwrap_or_default();
    let commands: Vec<_> = section
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("ripr "))
        .collect();
    let [line] = commands.as_slice() else {
        return Err(format!(
            "first run must name exactly one command, got:\n{section}"
        ));
    };
    let command = line.split_once("  ").map(|(part, _)| part).unwrap_or(line);
    if normalized(command) != "ripr check" {
        return Err(format!(
            "first run must be `ripr check` without a fixed base, got `{command}`"
        ));
    }
    if section.contains("--base") {
        return Err("first-run command must not hardcode --base".to_string());
    }
    Ok(command.to_string())
}

#[test]
fn rendered_default_help_routes_share_one_canonical_first_run() -> Result<(), String> {
    for args in [
        [].as_slice(),
        ["--help"].as_slice(),
        ["-h"].as_slice(),
        ["help"].as_slice(),
    ] {
        let stdout = rendered_help(args)?;
        // Keep this constant in sync with `help_overview_fits_one_screen` in
        // crates/ripr/src/cli/help.rs: #9865's exit-code/global-flag block
        // owns six of the budget's lines and the `ripr init --agents` route one
        // more, so the envelope is 49, not 40.
        if stdout.replace("\r\n", "\n").lines().count() > 49 {
            return Err(format!(
                "default help {args:?} exceeded the 49-line screen budget"
            ));
        }
        canonical_first_run_command(&stdout)?;
    }
    Ok(())
}

#[test]
fn first_run_guard_does_not_credit_a_later_correct_example() -> Result<(), String> {
    let changed = "```bash\nripr pilot\n```\nLater:\n```bash\nripr check\n```\n";
    if first_bash_block(changed)? == "ripr check" {
        return Err("a later command must not hide a wrong first-run route".to_string());
    }
    let readme = first_bash_block(&doc_section(ROOT_README, "## The first useful run")?)?;
    let install = readme
        .strip_suffix(README_ARCHIVE_CHECK)
        .ok_or("README negative controls need the guarded extracted command")?;
    for wrong in [
        " && ripr check",
        " ./ripr-bin/ripr check",
        " && ./ripr-bin/ripr doctor",
        " && ./ripr-bin/ripr pilot --root .",
        " && ./ripr-bin/ripr check --base origin/main",
    ] {
        if readme_first_run_checks_installed_archive(&format!("{install}{wrong}")) {
            return Err(format!("README first-run guard accepted `{wrong}`"));
        }
    }

    let quickstart = doc_section(QUICKSTART_DOC, "## CLI First Hour")?;
    for command in [
        "ripr doctor",
        "ripr pilot --root .",
        "ripr check --base origin/main",
    ] {
        let wrong = quickstart.replacen("\nripr check\n", &format!("\n{command}\n"), 1);
        if wrong == quickstart {
            return Err("Quickstart CLI negative control did not change a command".to_string());
        }
        if first_bash_block(&wrong)? == "ripr check" {
            return Err(format!(
                "Quickstart CLI first-run guard accepted `{command}` before a later correct example"
            ));
        }
    }
    Ok(())
}

/// First-run usability: a clean checkout needs a tracked source edit, and a
/// new file needs `git add -N PATH`. Command-only checks stay green if this
/// note is deleted (#8179 review 5543109598).
fn assert_clean_checkout_guidance(surface: &str, text: &str) -> Result<(), String> {
    let n = normalized(text);
    for needle in ["tracked source", "git add -N PATH"] {
        assert_contains(surface, &n, needle)?;
    }
    if !(n.contains("clean base") || n.contains("clean checkout")) {
        return Err(format!(
            "{surface} lost clean-base-branch first-run guidance"
        ));
    }
    for forbidden in ["is a clean bill of health", "commit your changes first"] {
        if n.contains(forbidden) {
            return Err(format!(
                "{surface} presents `{forbidden}` as first-run guidance"
            ));
        }
    }
    Ok(())
}

fn without_clean_checkout_note(text: &str) -> String {
    text.replace("git add -N PATH", "")
        .replace("tracked source", "")
}

#[test]
fn first_run_surfaces_require_clean_checkout_guidance() -> Result<(), String> {
    let readme = doc_section(ROOT_README, "## The first useful run")?;
    let quickstart = doc_section(QUICKSTART_DOC, "## CLI First Hour")?;
    let mut surfaces = vec![
        ("README first useful run".to_string(), readme),
        ("Quickstart CLI First Hour".to_string(), quickstart),
    ];
    for args in [
        [].as_slice(),
        ["--help"].as_slice(),
        ["-h"].as_slice(),
        ["help"].as_slice(),
    ] {
        surfaces.push((
            format!("rendered default help {args:?}"),
            rendered_help(args)?,
        ));
    }
    for (surface, text) in &surfaces {
        assert_clean_checkout_guidance(surface, text)?;
        let removed = without_clean_checkout_note(text);
        if assert_clean_checkout_guidance(surface, &removed).is_ok() {
            return Err(format!(
                "{surface} still passed after removing tracked-edit / git add -N PATH guidance"
            ));
        }
        let wrong = format!("{text}\nAn empty diff is a clean bill of health.\n");
        if assert_clean_checkout_guidance(surface, &wrong).is_ok() {
            return Err(format!(
                "{surface} accepted empty-diff-as-clean-bill-of-health guidance"
            ));
        }
    }
    let help = rendered_help(&["--help"])?;
    canonical_first_run_command(&without_clean_checkout_note(&help))?;
    Ok(())
}

/// #13323: the CLI First Hour must read run -> what you see -> what to do
/// next -> reference, so a reader wanting the first result no longer reads
/// progress rules, the glossary, the schema-value mapping, and JSON/agent
/// handling first. The excerpt must quote the checked fixture output, and
/// every piece of moved mechanism must live inside the marked reference
/// subsection.
fn quickstart_cli_first_hour_order(section: &str) -> Result<(), String> {
    let see = section
        .find("### What you see")
        .ok_or_else(|| "Quickstart CLI First Hour lost `### What you see`".to_string())?;
    let next = section
        .find("### What to do next")
        .ok_or_else(|| "Quickstart CLI First Hour lost `### What to do next`".to_string())?;
    let reference = section
        .find("### Reference: output mechanics and terms")
        .ok_or_else(|| {
            "Quickstart CLI First Hour lost `### Reference: output mechanics and terms`".to_string()
        })?;
    if !(see < next && next < reference) {
        return Err(
            "Quickstart CLI First Hour must read what-you-see, then what-to-do-next, then the reference"
                .to_string(),
        );
    }
    // The excerpt quotes the checked fixture output: whole lines, in order.
    let (_, after_fence) = section
        .split_once("```text\n")
        .ok_or_else(|| "Quickstart CLI First Hour excerpt lost its text fence".to_string())?;
    let (fence, _) = after_fence
        .split_once("```")
        .ok_or_else(|| "Quickstart CLI First Hour excerpt has no closing fence".to_string())?;
    let mut fixture_lines = BOUNDARY_GAP_HUMAN.lines();
    let mut quoted = 0;
    for line in fence.lines().filter(|l| !l.trim().is_empty()) {
        quoted += 1;
        if !fixture_lines.any(|fixture_line| fixture_line == line) {
            return Err(format!(
                "CLI First Hour excerpt line is missing or out of order in the fixture: {line}"
            ));
        }
    }
    if quoted < 4 {
        return Err("expected the CLI First Hour excerpt to quote at least four lines".to_string());
    }
    // The moved mechanism lives inside the reference subsection...
    let reference_body = &section[reference..];
    for needle in [
        "ripr progress:",
        "| Term |",
        "weakly_exposed",
        "canonical_next_action",
    ] {
        assert_contains(
            "Quickstart CLI First Hour reference",
            reference_body,
            needle,
        )?;
    }
    // ...and none of it may appear ahead of that subsection.
    let before_reference = &section[..reference];
    for needle in [
        "ripr progress:",
        "| Term |",
        "weakly_exposed",
        "canonical_next_action",
    ] {
        if before_reference.contains(needle) {
            return Err(format!(
                "Quickstart CLI First Hour mechanism `{needle}` moved ahead of the reference subsection"
            ));
        }
    }
    Ok(())
}

#[test]
fn quickstart_cli_first_hour_puts_the_result_before_the_reference() -> Result<(), String> {
    let section = doc_section(QUICKSTART_DOC, "## CLI First Hour")?;
    quickstart_cli_first_hour_order(&section)?;
    // Negative controls: a renamed reference heading, mechanism promoted
    // ahead of the result, and a dropped excerpt must each fail.
    let renamed = section.replace("### Reference: output mechanics and terms", "### Notes");
    if quickstart_cli_first_hour_order(&renamed).is_ok() {
        return Err(
            "CLI First Hour order guard accepted a renamed reference subsection".to_string(),
        );
    }
    let promoted = section.replacen(
        "### What you see",
        "### What you see\n\n`ripr progress: <stage> [<scope>]`\n",
        1,
    );
    if quickstart_cli_first_hour_order(&promoted).is_ok() {
        return Err(
            "CLI First Hour order guard accepted progress rules ahead of the result".to_string(),
        );
    }
    let no_excerpt = section.replacen("```text\n", "```\n", 1);
    if quickstart_cli_first_hour_order(&no_excerpt).is_ok() {
        return Err("CLI First Hour order guard accepted a dropped checked excerpt".to_string());
    }
    Ok(())
}

/// #7661: troubleshooting report links must open the swarm templates that
/// exist in this repo. The README already routes problem reports to
/// EffortlessMetrics/ripr-swarm/issues; QUICKSTART must not send the same
/// reader to EffortlessMetrics/ripr, which has neither template.
fn markdown_link(label: &str, url: &str) -> String {
    format!("[{label}]({url})")
}

fn assert_quickstart_report_links(doc: &str) -> Result<(), String> {
    let troubleshooting = doc_section(doc, "## Troubleshooting")?;
    for (label, url) in [
        ("first run report", SWARM_FIRST_RUN_REPORT),
        ("wrong finding report", SWARM_WRONG_VERDICT),
    ] {
        assert_contains(
            "docs/QUICKSTART.md troubleshooting",
            &troubleshooting,
            &markdown_link(label, url),
        )?;
    }
    for forbidden in [RIPR_FIRST_RUN_REPORT, RIPR_WRONG_VERDICT] {
        if troubleshooting.contains(forbidden) {
            return Err(format!(
                "docs/QUICKSTART.md troubleshooting still opens `{forbidden}`; those templates exist only on EffortlessMetrics/ripr-swarm"
            ));
        }
    }
    Ok(())
}

#[test]
fn quickstart_report_links_open_the_swarm_templates() -> Result<(), String> {
    assert_quickstart_report_links(QUICKSTART_DOC)?;
    assert_contains(
        "README.md problem reports",
        ROOT_README,
        "https://github.com/EffortlessMetrics/ripr-swarm/issues",
    )?;
    assert_contains(
        ".github/ISSUE_TEMPLATE/first_run_report.yml",
        FIRST_RUN_REPORT_TEMPLATE,
        "name: First run report",
    )?;
    assert_contains(
        ".github/ISSUE_TEMPLATE/wrong_verdict.yml",
        WRONG_VERDICT_TEMPLATE,
        "name: Wrong or misleading finding",
    )?;
    Ok(())
}

#[test]
fn quickstart_report_links_reject_the_release_repo_and_a_dropped_close() -> Result<(), String> {
    let release_repo = QUICKSTART_DOC
        .replace(SWARM_FIRST_RUN_REPORT, RIPR_FIRST_RUN_REPORT)
        .replace(SWARM_WRONG_VERDICT, RIPR_WRONG_VERDICT);
    if assert_quickstart_report_links(&release_repo).is_ok() {
        return Err("report-link guard accepted EffortlessMetrics/ripr template URLs".to_string());
    }
    let dropped = QUICKSTART_DOC.replace(
        "Still stuck, or ripr gave a wrong or confusing answer?",
        "Still stuck?",
    );
    let without_close = dropped
        .lines()
        .filter(|line| !line.contains("issues/new?template="))
        .collect::<Vec<_>>()
        .join("\n");
    if assert_quickstart_report_links(&without_close).is_ok() {
        return Err(
            "report-link guard accepted a troubleshooting section with no report URLs".to_string(),
        );
    }
    let unclickable = QUICKSTART_DOC
        .replace(
            &markdown_link("first run report", SWARM_FIRST_RUN_REPORT),
            &format!(
                "[first run report](https://github.com/EffortlessMetrics/ripr-swarm/issues) {SWARM_FIRST_RUN_REPORT}"
            ),
        )
        .replace(
            &markdown_link("wrong finding report", SWARM_WRONG_VERDICT),
            &format!(
                "[wrong finding report](https://github.com/EffortlessMetrics/ripr-swarm/issues) {SWARM_WRONG_VERDICT}"
            ),
        );
    if assert_quickstart_report_links(&unclickable).is_ok() {
        return Err(
            "report-link guard credited a plain-text swarm URL whose markdown link pointed elsewhere"
                .to_string(),
        );
    }
    Ok(())
}

/// PR #4196 review: the doctor exit-code guide must describe both profiles.
/// The default analysis profile keeps a missing or old toolchain advisory
/// (exit `0`); only `--profile source-build` fails on it. A guide that still
/// says a Rust root fails on a missing toolchain contradicts the binary.
#[test]
fn doctor_exit_code_guide_distinguishes_analysis_and_source_build() -> Result<(), String> {
    let section = normalized(&doc_section(EXIT_CODES_DOC, "## `ripr doctor` exit codes")?);
    let help = normalized(&rendered_help(&["doctor", "--help"])?);
    for needle in [
        "--profile source-build",
        "`advisory`",
        "does not change the exit code",
    ] {
        assert_contains("docs/EXIT_CODES.md doctor section", &section, needle)?;
    }
    assert_contains(
        "ripr doctor --help",
        &help,
        "--profile analysis|source-build",
    )?;
    if section.contains("fail on a missing manifest or toolchain") {
        return Err(
            "docs/EXIT_CODES.md still says the default doctor fails on a missing toolchain"
                .to_string(),
        );
    }
    Ok(())
}

/// #7450: the targeted-test workflow must produce cargo-mutants artifacts,
/// not assume `target/ripr/workflow/cargo-mutants.json` already exists.
#[test]
fn targeted_test_workflow_names_the_cargo_mutants_producer() -> Result<(), String> {
    let doc = include_str!("../../docs/TARGETED_TEST_WORKFLOW.md");
    let help = rendered_help(&["calibrate", "cargo-mutants", "--help"])?;
    for needle in [
        "cargo install cargo-mutants --locked",
        "cargo mutants",
        "mutants.out",
    ] {
        assert_contains("docs/TARGETED_TEST_WORKFLOW.md", doc, needle)?;
        assert_contains("ripr calibrate cargo-mutants --help", &help, needle)?;
    }
    if doc.contains("target/ripr/workflow/cargo-mutants.json") {
        return Err(
            "docs/TARGETED_TEST_WORKFLOW.md still points at a producer-less cargo-mutants.json path"
                .to_string(),
        );
    }
    Ok(())
}

/// #7451: naming mutants.json as a valid path is not the denominator
/// caveat. Help and the targeted-test workflow must say a mutants.json-only
/// import counts unexecuted candidates in matched_total.
#[test]
fn targeted_test_workflow_discloses_mutants_json_only_denominator() -> Result<(), String> {
    let doc = include_str!("../../docs/TARGETED_TEST_WORKFLOW.md");
    let help = rendered_help(&["calibrate", "cargo-mutants", "--help"])?;
    for needle in [
        "mutants.json-only",
        "unexecuted candidates",
        "matched_total",
        "no runtime observation",
    ] {
        assert_contains("docs/TARGETED_TEST_WORKFLOW.md", doc, needle)?;
        assert_contains("ripr calibrate cargo-mutants --help", &help, needle)?;
    }
    Ok(())
}

/// Every flag a public guide passes to a `ripr` command must be an option that
/// command's rendered help lists. The parser/help direction is already pinned
/// (#2342); this pins the guide/help direction so a renamed or removed flag
/// cannot survive in copy-paste examples.
#[test]
fn public_docs_only_pass_flags_the_command_help_lists() -> Result<(), String> {
    let mut cache = std::collections::BTreeMap::new();
    let drift = undocumented_doc_flags(PUBLIC_COMMAND_DOCS, &mut cache, &|args| {
        assert!(ripr_help::prepared_help_arguments(args), "{args:?}");
        run_ripr(args)
    })?;
    if !drift.is_empty() {
        return Err(format!(
            "documented flags drifted from the CLI:\n{}",
            drift.join("\n")
        ));
    }
    let checked = cache.values().filter(|help| help.is_some()).count();
    if checked < 10 {
        return Err(format!(
            "doc flag guard resolved only {checked} command help screens; the extractor lost its subjects"
        ));
    }
    Ok(())
}

const PORTABLE_TESTS: &[&str] = &[
    "help_documentation_links_work_outside_the_source_checkout",
    "pilot_help_describes_limit_summary_without_inventing_a_quote",
    "agent_setup_help_is_usable_without_repository_docs",
    "init_ci_provider_errors_recover_near_misses",
    "init_ci_provider_valid_preview_keeps_workflow_contract",
    "workflow_help_lists_the_five_governed_identities",
    "workflow_help_renders_one_workflow_with_bounded_sections",
    "unknown_workflow_fails_with_a_family_distinct_from_unknown_command",
    "default_help_keeps_the_task_roles_distinct",
    "exhaustive_help_keeps_the_same_roles_and_boundaries",
    "exhaustive_help_marks_non_public_rows_visibly",
    "help_screens_state_the_surfaces_the_parsers_accept",
    "bare_groups_display_their_documented_help",
    "discovery_rows_require_path_and_example_in_the_same_object",
    "group_help_preserves_explicit_errors_and_gate_flag_alias",
    "calibrate_help_names_how_to_produce_the_imported_artifacts",
    "calibrate_help_discloses_mutants_json_only_denominator",
    "outcome_help_matches_the_enforced_canonical_gap_contract",
    "agent_help_makes_repair_primary_without_removing_control_surfaces",
    "agent_help_and_missing_seam_refusal_agree_that_finding_ids_resolve",
    "agent_repair_help_names_the_primary_transaction_and_its_limits",
    "agent_repair_default_and_later_phase_selectors_match_help",
    "agent_repair_later_phases_require_existing_attempts_without_writes",
    "agent_repair_phase_refusals_render_scoped_recovery_without_writes",
    "agent_status_help_names_the_selected_store_and_exact_attempt_selection",
    "agent_subcommand_typos_render_scoped_recovery",
    "agent_subcommand_far_and_sibling_misses_render_no_suggestion",
    "agent_recovery_preserves_group_and_child_help",
    "help_index_routes_agent_repair_to_repair_help",
    "mode_help_names_index_scope_and_points_at_the_mode_table",
    "check_and_diff_help_state_the_real_base_default",
    "check_help_chooses_one_format_per_task",
    "doc_flag_guard_rejects_removed_flags_and_accepts_prose",
    "check_help_is_one_screen_and_all_is_the_full_reference",
    "check_help_all_is_a_parsed_flag_not_a_raw_scan",
    "check_help_wins_over_later_option_values",
    "default_help_discloses_exit_codes_and_global_verbose",
    "per_command_help_renders_the_catalog_example",
    "help_all_rejects_trailing_arguments",
    "help_all_flag_pair_is_rejected_outside_check",
    "help_route_typos_name_the_route_that_works",
];

#[cfg(target_os = "linux")]
#[test]
fn packed_guide_requires_the_verified_package_without_a_cargo_fallback() -> Result<(), String> {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};
    let scratch = ripr_help::Scratch::new("packed-guide-selector")?;
    let root = scratch.0.canonicalize().map_err(|e| e.to_string())?;
    let prepared = root.join("target/nextest/ci/prepared");
    std::fs::create_dir_all(&prepared).map_err(|e| e.to_string())?;
    let binary = prepared.join("ripr");
    std::fs::write(&binary, "package").map_err(|e| e.to_string())?;
    let select = |stdout: String, code: i32| {
        ripr_help::packed_candidate_using(&root, |command| {
            assert_eq!(command.get_program(), "python3");
            assert_eq!(command.get_current_dir(), Some(root.as_path()));
            let script = root.join("tools/ci/packed-nextest.py");
            assert!(command.get_args().eq([
                std::ffi::OsStr::new("-I"),
                script.as_os_str(),
                std::ffi::OsStr::new("select-guide"),
            ]));
            Ok(Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: stdout.as_bytes().to_vec(),
                stderr: Vec::new(),
            })
        })
    };
    let path = format!("{}\n", binary.display());
    assert_eq!(select(path.clone(), 0)?, binary);
    assert!(matches!(
        select(path.clone(), 1),
        Err(reason) if reason.starts_with("prepared guide help custody failed")
    ));
    let refused = Err("missing or foreign packed guide candidate".to_string());
    assert_eq!(select(String::new(), 0), refused);
    let foreign = format!("{}\n", root.join("target/debug/ripr").display());
    assert_eq!(select(foreign, 0), refused);
    assert_eq!(
        select(path.repeat(2), 0),
        Err("prepared guide help selected multiple paths".to_string())
    );
    std::fs::remove_file(&binary).map_err(|e| e.to_string())?;
    assert_eq!(select(path, 0), refused);
    Ok(())
}

/// Total budget for the packaged help-harness test's child steps (#19806).
const HELP_HARNESS_BUDGET: std::time::Duration = std::time::Duration::from_mins(20);

/// The rendered-help harness is a development test: the published package
/// carries none of `tests/` (#15216). Qualification compiles the same files
/// standalone against the installed candidate
/// (`candidate_harness/archive/help_contract.rs`); this compiles them the same
/// way against the checkout candidate.
#[test]
fn help_harness_stays_out_of_the_package_and_runs_every_case_standalone() -> Result<(), String> {
    use ripr_help::{
        Scratch, StepDeadline, candidate_binary_using, compile_portable, extracted_package,
        require_success, workspace,
    };
    // #19806: the five child steps share one total budget, well under what a
    // test shard has left after its other tests, so a stall fails here with
    // the step named instead of cancelling the shard at the job limit.
    let mut deadline = StepDeadline::new(HELP_HARNESS_BUDGET);
    let scratch = Scratch::new("packaged-help-contract")?;
    let extracted = extracted_package(&scratch.0, deadline.runner("package creation"))?;
    if extracted.join("tests").exists() {
        return Err(format!(
            "the published ripr package carries development tests under {}",
            extracted.join("tests").display()
        ));
    }
    let package = scratch.0.join("help-harness");
    for relative in [
        "tests/cli_help_hierarchy.rs",
        "tests/common/help_contract.rs",
        "tests/common/help_workspace.rs",
    ] {
        let target = package.join(relative);
        let parent = target
            .parent()
            .ok_or_else(|| format!("{relative} has no parent"))?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::copy(workspace().join("crates/ripr").join(relative), &target)
            .map_err(|error| format!("copy {relative}: {error}"))?;
    }
    let executable = scratch
        .0
        .join(format!("help-tests{}", std::env::consts::EXE_SUFFIX));
    let candidate = candidate_binary_using(deadline.runner("candidate build"))?;
    require_success(
        compile_portable(
            &package,
            &candidate,
            &executable,
            deadline.runner("standalone compile"),
        )?,
        "standalone help compile",
    )?;
    let mut list = std::process::Command::new(&executable);
    list.arg("--list").current_dir(&scratch.0);
    let inventory = require_success(
        deadline.run("standalone inventory", list)?,
        "standalone help inventory",
    )?;
    let inventory = String::from_utf8(inventory.stdout).map_err(|error| error.to_string())?;
    let actual = inventory
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .collect::<std::collections::BTreeSet<_>>();
    let expected = PORTABLE_TESTS
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    if actual != expected || actual.len() != PORTABLE_TESTS.len() {
        return Err(format!(
            "portable test inventory drifted: expected {expected:?}, got {actual:?}"
        ));
    }
    let mut execute = std::process::Command::new(&executable);
    execute.arg("--test-threads=1").current_dir(&scratch.0);
    let result = require_success(
        deadline.run("standalone execution", execute)?,
        "standalone help execution",
    )?;
    let text = String::from_utf8(result.stdout).map_err(|error| error.to_string())?;
    if !text.contains(&format!(
        "test result: ok. {} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
        PORTABLE_TESTS.len()
    )) {
        return Err(format!(
            "standalone harness did not run all {} portable cases:\n{text}",
            PORTABLE_TESTS.len()
        ));
    }
    // The successful compile, exact inventory and execution above establish
    // the pristine precondition for this same archive. Keeping the removal
    // control in this transaction avoids repeating package/build/compile setup
    // in a separate nextest process; no test result is reused across runs.
    let helper = package.join("tests/common/help_contract.rs");
    std::fs::remove_file(&helper).map_err(|error| error.to_string())?;
    let broken = scratch
        .0
        .join(format!("broken-tests{}", std::env::consts::EXE_SUFFIX));
    let output = compile_portable(
        &package,
        &candidate,
        &broken,
        deadline.runner("broken-helper compile"),
    )?;
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    if output.status.success() || broken.exists() || !diagnostic.contains("help_contract.rs") {
        return Err(format!(
            "removed helper did not reject the package compile ({})\n{diagnostic}",
            output.status
        ));
    }
    Ok(())
}

/// The "why ripr" page quotes real output and states the static-only limits.
/// Every quoted output line must exist in the checked fixture output, and the
/// page must keep its non-claims, so the pitch cannot drift from the product.
#[test]
fn why_ripr_quotes_checked_output_and_keeps_its_limits() -> Result<(), String> {
    let fence = WHY_RIPR_DOC
        .split("```text\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .ok_or("docs/WHY_RIPR.md must quote ripr output in a text block")?;
    let mut quoted = 0;
    let mut fixture_lines = BOUNDARY_GAP_HUMAN.lines();
    for line in fence.lines().filter(|l| !l.trim().is_empty()) {
        quoted += 1;
        // Whole lines, in fixture order (not merely somewhere in it).
        if !fixture_lines.any(|fixture_line| fixture_line == line) {
            return Err(format!(
                "quoted line is missing or out of order in the fixture: {line}"
            ));
        }
    }
    if quoted < 4 {
        return Err("expected the four-line boundary example".to_string());
    }
    for needle in [
        "does not run your tests or",
        "not a clean bill of health",
        "not a runtime mutation result",
    ] {
        assert_contains("docs/WHY_RIPR.md", WHY_RIPR_DOC, needle)?;
    }
    assert_contains("README.md", ROOT_README, "docs/WHY_RIPR.md")?;
    assert_contains(
        "docs/README.md",
        include_str!("../../docs/README.md"),
        "(WHY_RIPR.md)",
    )?;
    Ok(())
}

const LEAD_NEEDLES: [&str; 4] = [
    "Your tests pass. Would they notice if the change you just made were wrong?",
    "a changed behavior no test appears to check",
    "the missing case or assertion",
    "Where a repair route exists, it also names the test to add.",
];

fn lead_gap(doc: &str) -> Option<&'static str> {
    let lead = normalized(doc.split("\n## ").next().unwrap_or(doc));
    LEAD_NEEDLES
        .into_iter()
        .find(|needle| !lead.contains(needle))
}

/// The three public leads (README, crate README, quickstart) open with the
/// developer's question and carry the same bounded promise: a changed behavior
/// no test appears to check, the missing case or assertion, and the test to add
/// only where a repair route exists. Dropping the route qualifier would turn
/// the lead into an unconditional repair claim the status table denies.
#[test]
fn public_leads_ask_the_question_and_qualify_the_test_to_add() -> Result<(), String> {
    let leads: [(&str, &str); 3] = [
        ("README.md", ROOT_README),
        (
            "crates/ripr/README.md",
            include_str!("../../crates/ripr/README.md"),
        ),
        ("docs/QUICKSTART.md", QUICKSTART_DOC),
    ];
    for (name, doc) in leads {
        if let Some(missing) = lead_gap(doc) {
            return Err(format!("{name} lead is missing: {missing}"));
        }
    }
    // Negative control: the same check must reject an unqualified lead.
    let unqualified = normalized(ROOT_README).replace(
        "Where a repair route exists, it also names",
        "It also names",
    );
    if lead_gap(&unqualified).is_none() {
        return Err("an unqualified repair promise passed the lead check".to_string());
    }
    Ok(())
}

// Keep the fully qualified test selector stable when moving this guide check
// onto the required docs-only test target (#15796).
mod publish_rehearsal {
    mod tests {
        use std::fs;

        #[test]
        fn release_guide_binds_to_lockstep_contract_dependency() -> Result<(), String> {
            let ripr_manifest = fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../crates/ripr/Cargo.toml"
            ))
            .map_err(|e| format!("read ripr Cargo.toml: {e}"))?;
            let release_doc =
                fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/RELEASE.md"))
                    .map_err(|e| format!("read docs/RELEASE.md: {e}"))?;

            if ripr_manifest.contains("ripr-contract") {
                // Standalone product dry-run must not appear as an instruction line.
                for line in release_doc.lines() {
                    assert_ne!(
                        line.trim(),
                        "cargo publish -p ripr --dry-run",
                        "docs/RELEASE.md must not instruct standalone `cargo publish -p ripr --dry-run`"
                    );
                }
                // Commands must appear as instruction lines, not merely as a
                // substring of prose: a required command inside a "do not run"
                // sentence would otherwise satisfy the check.
                for required in [
                    "cargo xtask publish-dry-run",
                    "cargo xtask publish-precheck",
                    "cargo search ripr-contract",
                ] {
                    assert!(
                        release_doc
                            .lines()
                            .any(|line| line.trim_start().starts_with(required)),
                        "docs/RELEASE.md must give `{required}` as an instruction line, not only mention it"
                    );
                }
                // The real publish runs from the kept stage (#14198), so the guide
                // must name those exact commands. A prefix match would let the
                // `ripr-contract` line satisfy the `ripr` requirement.
                for required in [
                    "cargo publish --allow-dirty -p ripr-contract",
                    "cargo publish --allow-dirty -p ripr",
                ] {
                    assert!(
                        release_doc.lines().any(|line| line.trim() == required),
                        "docs/RELEASE.md must give `{required}` as its own instruction line"
                    );
                }
                for required in ["crates/ripr-contract", "Partial-publication recovery"] {
                    assert!(
                        release_doc.contains(required),
                        "docs/RELEASE.md missing lockstep publication requirement `{required}`"
                    );
                }
            }
            Ok(())
        }
    }
}
