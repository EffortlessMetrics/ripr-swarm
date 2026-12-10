use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::json;

mod root_contract;

const SKILLS: [&str; 7] = [
    "build-candidate",
    "deliver-goal",
    "deliver-pr",
    "finish-pr",
    "prepare-issue",
    "prepare-proof",
    "review-pr",
];

/// Product-surface module tokens that AGENTS.md, CLAUDE.md, and
/// docs/ARCHITECTURE.md must name. Pins the #1943/#3774 drift class:
/// those three maps cannot omit these backticked tokens. Adding a new
/// product-map surface means adding the token here and in all three maps.
/// This list is not parsed from `lib.rs`; `git`, `workspace_status`, and
/// private helpers stay off the product map.
const REQUIRED_ARCHITECTURE_MODULES: [&str; 10] = [
    "`domain`",
    "`app`",
    "`analysis`",
    "`output`",
    "`cli`",
    "`lsp`",
    "`agent`",
    "`config`",
    "`mcp`",
    "`provider_contract`",
];

const ARCHITECTURE_MAP_FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "docs/ARCHITECTURE.md"];

const ROOT_REVIEW_ROUTE_MARKER: &str = "review_route:root_to_review_pr";

const REVIEW_ROUTE_REQUIRED_MARKERS: [(&str, &str); 5] = [
    (
        "build-candidate",
        "review_route:build_candidate_to_review_pr",
    ),
    (
        "build-candidate",
        "review_route:repair_returns_to_same_candidate",
    ),
    ("deliver-pr", "review_route:deliver_pr_to_review_pr"),
    ("finish-pr", "review_route:finish_pr_requires_review_ready"),
    (
        "finish-pr",
        "review_route:finish_pr_resolves_repaired_threads",
    ),
];

const INCIDENT_ROUTE_REQUIRED_MARKERS: [(&str, &str); 14] = [
    ("finish-pr", "incident_route:currentness_before_class"),
    (
        "finish-pr",
        "incident_route:candidate_escape_revoke_repair_ready",
    ),
    (
        "finish-pr",
        "incident_route:candidate_escape_requires_proof_feedback",
    ),
    (
        "finish-pr",
        "incident_route:integration_not_behind_main_only",
    ),
    ("finish-pr", "incident_route:instrument_repair_before_retry"),
    (
        "finish-pr",
        "incident_route:infrastructure_same_subject_no_mutation",
    ),
    ("finish-pr", "incident_route:superseded_no_h2_contamination"),
    ("finish-pr", "incident_route:not_proven_no_convenient_retry"),
    ("finish-pr", "incident_route:retain_incident_lineage"),
    ("deliver-pr", "incident_route:currentness_before_class"),
    ("deliver-pr", "incident_route:no_poll_child"),
    ("deliver-pr", "incident_route:same_subject_retry_bounded"),
    (
        "deliver-goal",
        "incident_route:main_unhealthy_repository_owner",
    ),
    ("deliver-goal", "incident_route:release_claim_local_context"),
];

const REVIEW_PR_REQUIRED_MARKERS: [&str; 17] = [
    "review_contract:exact_head_binding",
    "review_contract:non_mutating_inspection_workspace",
    "review_contract:semantic_owner_and_consumers",
    "review_contract:wrong_behavior_oracle_challenge",
    "review_contract:rendered_behavior",
    "review_contract:contract_parity",
    "review_contract:platform_relevance",
    "review_contract:exact_head_ci_receipts",
    "review_contract:denominator_honesty",
    "review_contract:mutation_or_removal_challenge",
    "review_contract:no_threads_is_not_review",
    "review_contract:green_ci_is_not_semantic_review",
    "review_contract:clean_review_record_not_lgtm",
    "review_contract:author_self_review_comment",
    "review_contract:review_ready_gate",
    "review_contract:repair_same_candidate",
    "review_contract:blocked_is_not_human_cause",
];

/// Pin declarations, not model compliance or semantic truth of the prose.
/// AGENTS/.agents and CLAUDE/.claude retain separate provider routing.
const AGENTS_ROOT_OPERATING_MARKERS: [&str; 5] = [
    "operating_contract:primary_authority",
    "operating_contract:routine_repo_writes",
    "operating_contract:ordinary_squash_merge",
    "operating_contract:delivery_state_ladder",
    "operating_contract:host_shell_detection",
];

const AGENTS_SKILL_OPERATING_MARKERS: [(&str, &str); 20] = [
    ("deliver-goal", "goal_contract:parent_end_state"),
    ("deliver-goal", "goal_contract:progress_denominator"),
    ("deliver-goal", "goal_contract:local_work_not_delivery"),
    (
        "deliver-goal",
        "goal_contract:waiting_lane_not_global_blocker",
    ),
    (
        "deliver-goal",
        "goal_contract:subgoal_does_not_close_parent",
    ),
    (
        "deliver-goal",
        "goal_contract:primary_sources_before_summary",
    ),
    ("deliver-pr", "pr_contract:current_claim_search"),
    ("deliver-pr", "pr_contract:duplicate_check_before_conflict"),
    ("deliver-pr", "pr_contract:behind_only_no_restack"),
    ("deliver-pr", "pr_contract:routine_repo_writes"),
    ("deliver-pr", "pr_contract:ordinary_squash_merge"),
    ("deliver-pr", "pr_contract:local_commit_not_delivery"),
    ("build-candidate", "candidate_contract:host_shell_detection"),
    ("build-candidate", "candidate_contract:focused_local_proof"),
    ("build-candidate", "candidate_contract:one_writer_worktree"),
    (
        "build-candidate",
        "candidate_contract:publish_for_remote_evidence",
    ),
    ("finish-pr", "finish_contract:routine_repo_writes"),
    ("finish-pr", "finish_contract:ordinary_squash_merge"),
    ("finish-pr", "finish_contract:duplicate_recheck"),
    ("finish-pr", "finish_contract:behind_only_no_restack"),
];

const OPERATING_MARKER_PREFIXES: [&str; 4] = [
    "goal_contract:",
    "pr_contract:",
    "candidate_contract:",
    "finish_contract:",
];

const PROVIDERS: [(&str, &str, &str, &str, Option<&str>); 3] = [
    (
        "codex",
        "AGENTS.md",
        ".agents/skills",
        ".claude/skills",
        Some("AGENTS.override.md"),
    ),
    (
        "claude",
        "CLAUDE.md",
        ".claude/skills",
        ".agents/skills",
        None,
    ),
    (
        "zcode",
        "AGENTS.md",
        ".agents/skills",
        ".claude/skills",
        None,
    ),
];

pub fn check() -> Result<(), String> {
    let mut findings = Vec::new();
    root_contract::validate(&mut findings);
    validate_architecture_maps(&mut findings);
    validate_agents_operating_contract(&mut findings);
    validate_shared_review_conversation_route(&mut findings);
    validate_gemini_route(&mut findings);
    for (provider, instructions, root, other_root, override_path) in PROVIDERS {
        let text = match fs::read_to_string(instructions) {
            Ok(text) => text,
            Err(error) => {
                findings.push(format!("{provider}: {instructions} unreadable: {error}"));
                String::new()
            }
        };
        if !text.contains(root) {
            findings.push(format!(
                "{provider}: {instructions} does not point at {root}"
            ));
        }
        if has_active_reference(&text, other_root) {
            findings.push(format!("{provider}: root imports {other_root}"));
        }
        let mut provider_text = text.clone();
        if let Some(override_path) = override_path {
            match fs::read_to_string(override_path) {
                Ok(override_text) => {
                    if !override_text.contains(root) {
                        findings.push(format!(
                            "{provider}: {override_path} does not point at {root}"
                        ));
                    }
                    if has_active_reference(&override_text, other_root) {
                        findings.push(format!("{provider}: {override_path} imports {other_root}"));
                    }
                    for finding in override_operating_contract_findings(&override_text) {
                        findings.push(format!("{provider}: {override_path} {finding}"));
                    }
                    provider_text.push('\n');
                    provider_text.push_str(&override_text);
                }
                Err(error) => {
                    findings.push(format!("{provider}: {override_path} unreadable: {error}"))
                }
            }
        }
        let routing_text = provider_text.clone();
        validate_root_review_route(provider, &routing_text, &mut findings);
        for skill in SKILLS {
            let relative = format!("{root}/{skill}/SKILL.md");
            let path = Path::new(&relative);
            let skill_text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) => {
                    findings.push(format!("{provider}: {relative} unreadable: {error}"));
                    continue;
                }
            };
            let mut lines = skill_text.lines();
            if lines.next() != Some("---") {
                findings.push(format!("{provider}: {relative} has no frontmatter"));
                continue;
            }
            let mut name = None;
            let mut description = false;
            let mut closed = false;
            for line in lines {
                if line == "---" {
                    closed = true;
                    break;
                }
                if let Some(value) = line.strip_prefix("name:") {
                    name = Some(value.trim());
                }
                if let Some(value) = line.strip_prefix("description:") {
                    description = !value.trim().is_empty();
                }
            }
            if !closed || name != Some(skill) || !description {
                findings.push(format!("{provider}: {relative} has invalid frontmatter"));
            }
            if has_active_reference(&skill_text, other_root) {
                findings.push(format!("{provider}: {relative} imports {other_root}"));
            }
            for sibling in SKILLS {
                if skill_text.contains(sibling)
                    && !Path::new(&format!("{root}/{sibling}/SKILL.md")).is_file()
                {
                    findings.push(format!(
                        "{provider}: {relative} references missing {sibling}"
                    ));
                }
            }
            for finding in review_route_findings(skill, &skill_text) {
                findings.push(format!("{provider}: {relative} {finding}"));
            }
            for finding in incident_route_findings(skill, &skill_text) {
                findings.push(format!("{provider}: {relative} {finding}"));
            }
            if skill == "finish-pr" {
                if !skill_text.contains("REVIEW_READY") {
                    findings.push(format!(
                        "{provider}: {relative} can converge without REVIEW_READY"
                    ));
                }
                for finding in shared_finish_pr_route_findings(&skill_text) {
                    findings.push(format!("{provider}: {relative} {finding}"));
                }
            }
            if skill == "review-pr" {
                validate_review_pr_contract(provider, &relative, &skill_text, &mut findings);
            }
            provider_text.push('\n');
            provider_text.push_str(&skill_text);
        }
        if provider_text.contains("## Orchestration Operating Model")
            || provider_text.contains("Use role-specific workers")
            || provider_text.contains("### Wave discipline")
        {
            findings.push(format!(
                "{provider}: retired fixed-role orchestration is active"
            ));
        }
        let lines = provider_text.lines().collect::<Vec<_>>();
        for token in [
            "active-goal",
            "current-writer",
            "current-stage",
            "liveness",
            "candidate-frontier",
        ] {
            for (index, line) in lines.iter().enumerate() {
                let lower = line.to_ascii_lowercase();
                if lower.contains(token) && !negative_context(&lines, index) {
                    findings.push(format!(
                        "{provider}: active orchestration authority contains {token}: {line}"
                    ));
                }
            }
        }
        let has_active_kiro = lines.iter().enumerate().any(|(index, line)| {
            let lower = line.to_ascii_lowercase();
            lower.contains("kiro")
                && (lower.contains("route")
                    || lower.contains("lifecycle")
                    || lower.contains("overlay")
                    || lower.contains("skill"))
                && !negative_context(&lines, index)
        });
        if has_active_kiro {
            findings.push(format!(
                "{provider}: active Kiro lifecycle route is present"
            ));
        }
        for state in [
            "PR_IN_FLIGHT",
            "GOAL_IN_FLIGHT",
            "NEEDS_OWNER_DECISION",
            "NOT_ESTABLISHED",
            "REVIEW_READY",
            "REPAIR_REQUIRED",
        ] {
            if !provider_text.contains(state) {
                findings.push(format!("{provider}: required state absent: {state}"));
            }
        }
    }
    let status = if findings.is_empty() {
        "pass"
    } else {
        "failed"
    };
    let report = json!({
        "schema_version": "0.1",
        "status": status,
        "findings": findings,
        "not_enforced": [
            "prose identity outside the shared evidence block", "section-order symmetry", "equal agent counts",
            "equal model choices", "one role per pass",
            "one provider as generated canonical source", "mandatory separate reviewer identity",
            "semantic truth of declared review and operating contract markers",
            "full prose identity beyond the checked operating markers and shared evidence block",
            "provider runtime loading and compliance"
        ]
    });
    crate::write_report(
        "agent-skills.json",
        &(serde_json::to_string_pretty(&report)
            .map_err(|error| format!("serialize agent skills report: {error}"))?
            + "\n"),
    )?;
    let mut markdown = format!("# Agent skill structure\n\n- Status: {status}\n\n");
    markdown.push_str(
        "Scope: checked files, declared markers, routes, required precommit inventories, \
         and shared evidence-block equality. This is not proof of \
         semantic consistency, provider runtime loading, or agent compliance.\n\n",
    );
    if findings.is_empty() {
        markdown.push_str("## Findings\n\n- none\n");
    } else {
        markdown.push_str("## Findings\n\n");
        for finding in &findings {
            markdown.push_str(&format!("- {finding}\n"));
        }
    }
    crate::write_report("agent-skills.md", &markdown)?;
    if status == "pass" {
        println!("check-agent-skills: pass (target/ripr/reports/agent-skills.md)");
        Ok(())
    } else {
        Err(format!(
            "check-agent-skills found {} issue(s); see target/ripr/reports/agent-skills.md",
            report["findings"].as_array().map_or(0, Vec::len)
        ))
    }
}

fn validate_architecture_maps(findings: &mut Vec<String>) {
    for path in ARCHITECTURE_MAP_FILES {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                findings.push(format!("architecture-map: {path} unreadable: {error}"));
                continue;
            }
        };
        findings.extend(architecture_map_findings(path, &text));
    }
}

fn architecture_map_findings(path: &str, text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for module in REQUIRED_ARCHITECTURE_MODULES {
        if !text.contains(module) {
            findings.push(format!(
                "architecture-map: {path} omits required module token {module}"
            ));
        }
    }
    findings
}

fn validate_agents_operating_contract(findings: &mut Vec<String>) {
    for (instructions, skill_root) in [
        ("AGENTS.md", ".agents/skills"),
        ("CLAUDE.md", ".claude/skills"),
    ] {
        let root_text = match fs::read_to_string(instructions) {
            Ok(text) => text,
            Err(error) => {
                findings.push(format!(
                    "operating-contract: {instructions} unreadable: {error}"
                ));
                continue;
            }
        };
        for finding in closed_marker_findings(
            &root_text,
            "operating_contract:",
            &AGENTS_ROOT_OPERATING_MARKERS,
        ) {
            findings.push(format!("operating-contract: {instructions} {finding}"));
        }

        for skill in SKILLS {
            let relative = format!("{skill_root}/{skill}/SKILL.md");
            let skill_text = match fs::read_to_string(&relative) {
                Ok(text) => text,
                Err(error) => {
                    findings.push(format!(
                        "operating-contract: {relative} unreadable: {error}"
                    ));
                    continue;
                }
            };
            for finding in skill_operating_contract_findings(skill, &skill_text) {
                findings.push(format!("operating-contract: {relative} {finding}"));
            }
        }
    }
}

/// The override is a bootstrap to the checked root, not another declaration owner.
/// Reject known and unknown operating declarations from every reserved family.
fn override_operating_contract_findings(text: &str) -> Vec<String> {
    let mut counts = declared_operating_marker_counts(text);
    counts.extend(declared_marker_counts(text, "operating_contract:"));
    counts
        .keys()
        .map(|marker| {
            format!(
                "declares operating marker `{marker}` in the override; use its root or skill owner"
            )
        })
        .collect()
}

fn skill_operating_contract_findings(skill: &str, text: &str) -> Vec<String> {
    let counts = declared_operating_marker_counts(text);
    let mut findings = Vec::new();

    for (_, required) in AGENTS_SKILL_OPERATING_MARKERS
        .iter()
        .filter(|(owner, _)| *owner == skill)
    {
        match counts.get(*required).copied().unwrap_or(0) {
            0 => findings.push(format!("is missing marker `{required}`")),
            1 => {}
            count => findings.push(format!("declares marker `{required}` {count} times")),
        }
    }

    for declared in counts.keys() {
        match AGENTS_SKILL_OPERATING_MARKERS
            .iter()
            .find(|(_, marker)| *marker == declared.as_str())
        {
            None => findings.push(format!("declares unknown marker `{declared}`")),
            Some((owner, _)) if *owner != skill => findings.push(format!(
                "declares marker `{declared}` owned by `{owner}`, not `{skill}`"
            )),
            Some(_) => {}
        }
    }
    findings
}

fn declared_operating_marker_counts(text: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for prefix in OPERATING_MARKER_PREFIXES {
        for (marker, count) in declared_marker_counts(text, prefix) {
            *counts.entry(marker).or_insert(0) += count;
        }
    }
    counts
}

fn closed_marker_findings(text: &str, prefix: &str, required: &[&str]) -> Vec<String> {
    let counts = declared_marker_counts(text, prefix);
    let mut findings = Vec::new();
    for marker in required {
        match counts.get(*marker).copied().unwrap_or(0) {
            0 => findings.push(format!("is missing marker `{marker}`")),
            1 => {}
            count => findings.push(format!("declares marker `{marker}` {count} times")),
        }
    }
    for declared in counts.keys() {
        if !required.contains(&declared.as_str()) {
            findings.push(format!("declares unknown marker `{declared}`"));
        }
    }
    findings
}

// Structural routing only: this does not establish semantic agreement or agent compliance.
fn shared_finish_pr_route_findings(skill_text: &str) -> Vec<String> {
    [
        "../../../docs/PR_AUTOMATION.md#pr-body-admission-contract",
        "../../../docs/agent-context/review-conversations.md",
    ]
    .iter()
    .filter(|route| !skill_text.contains(**route))
    .map(|route| format!("is missing shared finish-pr route `{route}`"))
    .collect()
}

// This is a source-level check. Gemini's actual context and skill loading
// still require a runtime observation.
fn validate_gemini_route(findings: &mut Vec<String>) {
    match gemini_route_inputs() {
        Ok((pointer, competing_paths)) => {
            if !matches!(pointer.as_slice(), b"@./AGENTS.md\n" | b"@./AGENTS.md\r\n") {
                findings.push("gemini: GEMINI.md must contain only @./AGENTS.md".into());
            }
            for path in competing_paths {
                findings.push(format!(
                    "gemini: {path} conflicts with the shared AGENTS.md and .agents/skills route"
                ));
            }
        }
        Err(error) => findings.push(error),
    }
}

pub(crate) fn gemini_route_inputs() -> Result<(Vec<u8>, Vec<&'static str>), String> {
    let metadata = fs::symlink_metadata("GEMINI.md")
        .map_err(|error| format!("gemini: GEMINI.md unreadable: {error}"))?;
    if !metadata.is_file() {
        return Err("gemini: GEMINI.md must be a regular file".into());
    }
    let pointer =
        fs::read("GEMINI.md").map_err(|error| format!("gemini: GEMINI.md unreadable: {error}"))?;
    let mut competing_paths = Vec::new();
    for path in [".gemini/settings.json", ".gemini/skills"] {
        match fs::symlink_metadata(path) {
            Ok(_) => competing_paths.push(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("gemini: cannot inspect {path}: {error}")),
        }
    }
    Ok((pointer, competing_paths))
}

fn validate_shared_review_conversation_route(findings: &mut Vec<String>) {
    let read = |path: &str, findings: &mut Vec<String>| match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            findings.push(format!(
                "shared review conversation route: {path} unreadable: {error}"
            ));
            String::new()
        }
    };
    let automation = read("docs/PR_AUTOMATION.md", findings);
    let recipe = read("docs/agent-context/review-conversations.md", findings);
    findings.extend(shared_review_conversation_findings(&automation, &recipe));
}

fn shared_review_conversation_findings(automation: &str, recipe: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let inventory = automation
        .split_once("### Review conversation inventory\n")
        .map_or("", |(_, rest)| rest);
    let inventory = inventory
        .split_once("\n##")
        .map_or(inventory, |(section, _)| section);
    if !inventory.contains("(agent-context/review-conversations.md)") {
        findings.push(
            "shared review conversation inventory is missing the neutral recipe route".into(),
        );
    }
    for (owner, text) in [("inventory", inventory), ("recipe", recipe)] {
        for provider_root in [".agents/skills", ".claude/skills"] {
            if has_active_reference(text, provider_root) {
                findings.push(format!(
                    "shared review conversation {owner} imports provider-specific {provider_root}"
                ));
            }
        }
    }
    findings
}

fn validate_root_review_route(provider: &str, routing_text: &str, findings: &mut Vec<String>) {
    let counts = declared_marker_counts(routing_text, "review_route:");
    match counts.get(ROOT_REVIEW_ROUTE_MARKER).copied().unwrap_or(0) {
        0 => findings.push(format!(
            "{provider}: root instructions are missing `{ROOT_REVIEW_ROUTE_MARKER}`"
        )),
        1 => {}
        count => findings.push(format!(
            "{provider}: root instructions declare `{ROOT_REVIEW_ROUTE_MARKER}` {count} times"
        )),
    }
    for declared in counts.keys() {
        if declared.as_str() != ROOT_REVIEW_ROUTE_MARKER {
            findings.push(format!(
                "{provider}: root instructions declare unknown review route marker `{declared}`"
            ));
        }
    }
}

fn review_route_findings(skill: &str, skill_text: &str) -> Vec<String> {
    let counts = declared_marker_counts(skill_text, "review_route:");
    let mut findings = Vec::new();

    for (_, required) in REVIEW_ROUTE_REQUIRED_MARKERS
        .iter()
        .filter(|(owner, _)| *owner == skill)
    {
        match counts.get(*required).copied().unwrap_or(0) {
            0 => findings.push(format!("is missing review route marker `{required}`")),
            1 => {}
            count => findings.push(format!(
                "declares review route marker `{required}` {count} times"
            )),
        }
    }
    for declared in counts.keys() {
        if !REVIEW_ROUTE_REQUIRED_MARKERS
            .iter()
            .any(|(owner, marker)| *owner == skill && *marker == declared.as_str())
        {
            findings.push(format!("declares unknown review route marker `{declared}`"));
        }
    }
    findings
}

fn incident_route_findings(skill: &str, skill_text: &str) -> Vec<String> {
    let counts = declared_marker_counts(skill_text, "incident_route:");
    let mut findings = Vec::new();

    for (_, required) in INCIDENT_ROUTE_REQUIRED_MARKERS
        .iter()
        .filter(|(owner, _)| *owner == skill)
    {
        match counts.get(*required).copied().unwrap_or(0) {
            0 => findings.push(format!("is missing incident route marker `{required}`")),
            1 => {}
            count => findings.push(format!(
                "declares incident route marker `{required}` {count} times"
            )),
        }
    }
    for declared in counts.keys() {
        if !INCIDENT_ROUTE_REQUIRED_MARKERS
            .iter()
            .any(|(owner, marker)| *owner == skill && *marker == declared.as_str())
        {
            findings.push(format!(
                "declares unknown incident route marker `{declared}`"
            ));
        }
    }
    findings
}

fn validate_review_pr_contract(
    provider: &str,
    relative: &str,
    skill_text: &str,
    findings: &mut Vec<String>,
) {
    for finding in review_pr_contract_findings(skill_text) {
        findings.push(format!("{provider}: {relative} {finding}"));
    }
}

fn review_pr_contract_findings(skill_text: &str) -> Vec<String> {
    let counts = declared_marker_counts(skill_text, "review_contract:");
    let mut findings = Vec::new();

    for required in REVIEW_PR_REQUIRED_MARKERS {
        match counts.get(required).copied().unwrap_or(0) {
            0 => findings.push(format!("is missing review contract marker `{required}`")),
            1 => {}
            count => findings.push(format!(
                "declares review contract marker `{required}` {count} times"
            )),
        }
    }
    for declared in counts.keys() {
        if !REVIEW_PR_REQUIRED_MARKERS.contains(&declared.as_str()) {
            findings.push(format!(
                "declares unknown review contract marker `{declared}`"
            ));
        }
    }
    findings
}

fn declared_marker_counts(skill_text: &str, prefix: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for line in skill_text.lines() {
        let trimmed = line.trim();
        let Some(marker) = trimmed
            .strip_prefix("- `")
            .and_then(|value| value.strip_suffix('`'))
        else {
            continue;
        };
        let marker = marker.to_ascii_lowercase();
        if marker.starts_with(prefix) {
            *counts.entry(marker).or_insert(0) += 1;
        }
    }
    counts
}

fn has_active_reference(text: &str, target: &str) -> bool {
    let lines = text.lines().collect::<Vec<_>>();
    lines
        .iter()
        .enumerate()
        .any(|(index, line)| line.contains(target) && !negative_context(&lines, index))
}

fn negative_context(lines: &[&str], index: usize) -> bool {
    (0..=2).any(|offset| {
        index
            .checked_sub(offset)
            .and_then(|candidate| lines.get(candidate))
            .map(|line| line.to_ascii_lowercase())
            .is_some_and(|line| {
                line.contains("do not")
                    || line.contains("no ")
                    || line.contains("without ")
                    || line.contains("instead of")
                    || line.contains("rather than")
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_bootstrap_rejects_operating_declarations() -> Result<(), String> {
        let bootstrap = include_str!("../../../AGENTS.override.md");
        let findings = override_operating_contract_findings(bootstrap);
        if !findings.is_empty() {
            return Err(format!("checked-in bootstrap failed: {findings:?}"));
        }
        let markers = AGENTS_ROOT_OPERATING_MARKERS.iter().copied().chain(
            AGENTS_SKILL_OPERATING_MARKERS
                .iter()
                .map(|(_, marker)| *marker),
        );
        for marker in markers {
            let mutated = format!("{bootstrap}\n- `{marker}`\n");
            let findings = override_operating_contract_findings(&mutated);
            let expected = vec![format!(
                "declares operating marker `{marker}` in the override; use its root or skill owner"
            )];
            if findings != expected {
                return Err(format!("override accepted {marker}: {findings:?}"));
            }
        }
        for prefix in std::iter::once("operating_contract:").chain(OPERATING_MARKER_PREFIXES) {
            let marker = format!("{prefix}invented_permission");
            let mutated = format!("{bootstrap}\n- `{marker}`\n");
            if override_operating_contract_findings(&mutated).len() != 1 {
                return Err(format!("override accepted unknown marker {marker}"));
            }
        }
        Ok(())
    }

    fn incident_route_skill_text(skill: &str) -> String {
        INCIDENT_ROUTE_REQUIRED_MARKERS
            .iter()
            .filter(|(owner, _)| *owner == skill)
            .map(|(_, marker)| format!("- `{marker}`"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn incident_route_markers_reject_each_missing_duplicate_and_foreign_declaration()
    -> Result<(), String> {
        for skill in ["finish-pr", "deliver-pr", "deliver-goal"] {
            let complete = incident_route_skill_text(skill);
            let findings = incident_route_findings(skill, &complete);
            if !findings.is_empty() {
                return Err(format!("{skill} complete set was rejected: {findings:?}"));
            }
            let Some((_, marker)) = INCIDENT_ROUTE_REQUIRED_MARKERS
                .iter()
                .find(|(owner, _)| *owner == skill)
            else {
                return Err(format!("{skill} declares no incident route markers"));
            };
            let line = format!("- `{marker}`");
            let missing = complete.replacen(&line, "", 1);
            if incident_route_findings(skill, &missing).len() != 1 {
                return Err(format!("{skill} accepted a missing marker `{marker}`"));
            }
            let duplicate = format!("{complete}\n{line}");
            if incident_route_findings(skill, &duplicate).len() != 1 {
                return Err(format!("{skill} accepted a duplicate marker `{marker}`"));
            }
            let unknown = format!("{complete}\n- `incident_route:invented_route`");
            if incident_route_findings(skill, &unknown).len() != 1 {
                return Err(format!("{skill} accepted an unknown marker"));
            }
        }
        let foreign = format!(
            "{}\n- `incident_route:instrument_repair_before_retry`",
            incident_route_skill_text("deliver-pr")
        );
        if incident_route_findings("deliver-pr", &foreign).len() != 1 {
            return Err("deliver-pr accepted a finish-pr-owned marker".to_string());
        }
        Ok(())
    }

    #[test]
    fn operating_markers_reject_each_missing_and_duplicate_declaration() -> Result<(), String> {
        let root = AGENTS_ROOT_OPERATING_MARKERS
            .iter()
            .map(|marker| format!("- `{marker}`"))
            .collect::<Vec<_>>()
            .join("\n");
        for marker in AGENTS_ROOT_OPERATING_MARKERS {
            for changed in [
                root.replace(&format!("- `{marker}`"), ""),
                format!("{root}\n- `{marker}`"),
            ] {
                let findings = closed_marker_findings(
                    &changed,
                    "operating_contract:",
                    &AGENTS_ROOT_OPERATING_MARKERS,
                );
                if findings.len() != 1 || !findings[0].contains(marker) {
                    return Err(format!("root mutation was not isolated: {findings:?}"));
                }
            }
        }
        for skill in SKILLS {
            let complete = AGENTS_SKILL_OPERATING_MARKERS
                .iter()
                .filter(|(owner, _)| *owner == skill)
                .map(|(_, marker)| format!("- `{marker}`"))
                .collect::<Vec<_>>()
                .join("\n");
            if !skill_operating_contract_findings(skill, &complete).is_empty() {
                return Err(format!("valid operating markers rejected for {skill}"));
            }
            for (_, marker) in AGENTS_SKILL_OPERATING_MARKERS
                .iter()
                .filter(|(owner, _)| *owner == skill)
            {
                for changed in [
                    complete.replace(&format!("- `{marker}`"), ""),
                    format!("{complete}\n- `{marker}`"),
                ] {
                    let findings = skill_operating_contract_findings(skill, &changed);
                    if findings.len() != 1 || !findings[0].contains(marker) {
                        return Err(format!("skill mutation was not isolated: {findings:?}"));
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn negative_context_accepts_rejection_phrases_but_not_active_state() -> Result<(), String> {
        let instead_of = [
            "Bind background work to its retained task/session handle",
            "instead of guessing liveness from process names.",
        ];
        if !negative_context(&instead_of, 1) {
            return Err("`instead of` should mark a rejected orchestration term".to_string());
        }

        let rather_than = [
            "Task liveness must be bound to the retained task/session handle rather than",
            "a guessed process name.",
        ];
        if !negative_context(&rather_than, 0) {
            return Err("`rather than` should mark a rejected orchestration term".to_string());
        }

        let active = ["Track liveness with a process-name registry."];
        if negative_context(&active, 0) {
            return Err("active orchestration state must not be treated as rejected".to_string());
        }
        Ok(())
    }

    #[test]
    fn operating_contract_markers_are_closed_and_discriminating() -> Result<(), String> {
        let complete = AGENTS_ROOT_OPERATING_MARKERS
            .iter()
            .map(|marker| format!("- `{marker}`"))
            .collect::<Vec<_>>()
            .join("\n");
        let findings = closed_marker_findings(
            &complete,
            "operating_contract:",
            &AGENTS_ROOT_OPERATING_MARKERS,
        );
        if !findings.is_empty() {
            return Err(format!(
                "complete operating contract unexpectedly failed: {findings:?}"
            ));
        }

        let removed = AGENTS_ROOT_OPERATING_MARKERS[0];
        let incomplete = complete.replace(&format!("- `{removed}`"), "");
        let findings = closed_marker_findings(
            &incomplete,
            "operating_contract:",
            &AGENTS_ROOT_OPERATING_MARKERS,
        );
        let expected = vec![format!("is missing marker `{removed}`")];
        if findings != expected {
            return Err(format!(
                "operating contract omission should report only `{removed}`, got {findings:?}"
            ));
        }

        let unknown = format!("{complete}\n- `operating_contract:invented_permission`");
        let findings = closed_marker_findings(
            &unknown,
            "operating_contract:",
            &AGENTS_ROOT_OPERATING_MARKERS,
        );
        let expected =
            vec!["declares unknown marker `operating_contract:invented_permission`".to_string()];
        if findings != expected {
            return Err(format!(
                "unknown operating contract marker was not isolated: {findings:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn skill_operating_markers_reject_foreign_and_ungoverned() -> Result<(), String> {
        let complete = AGENTS_SKILL_OPERATING_MARKERS
            .iter()
            .filter(|(owner, _)| *owner == "deliver-pr")
            .map(|(_, marker)| format!("- `{marker}`"))
            .collect::<Vec<_>>()
            .join("\n");
        let findings = skill_operating_contract_findings("deliver-pr", &complete);
        if !findings.is_empty() {
            return Err(format!(
                "complete deliver-pr operating contract unexpectedly failed: {findings:?}"
            ));
        }

        let foreign_marker = "candidate_contract:host_shell_detection";
        let foreign = format!("{complete}\n- `{foreign_marker}`");
        let findings = skill_operating_contract_findings("deliver-pr", &foreign);
        let expected = vec![format!(
            "declares marker `{foreign_marker}` owned by `build-candidate`, not `deliver-pr`"
        )];
        if findings != expected {
            return Err(format!(
                "foreign-family marker bypassed ownership: {findings:?}"
            ));
        }

        let unknown = format!("{complete}\n- `pr_contract:invented_permission`");
        let findings = skill_operating_contract_findings("deliver-pr", &unknown);
        let expected =
            vec!["declares unknown marker `pr_contract:invented_permission`".to_string()];
        if findings != expected {
            return Err(format!(
                "unknown skill marker was not isolated: {findings:?}"
            ));
        }

        let ungoverned = "- `goal_contract:parent_end_state`";
        let findings = skill_operating_contract_findings("prepare-proof", ungoverned);
        let expected = vec![
            "declares marker `goal_contract:parent_end_state` owned by `deliver-goal`, not `prepare-proof`"
                .to_string(),
        ];
        if findings != expected {
            return Err(format!(
                "operating marker in ungoverned skill was not rejected: {findings:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn review_contract_markers_are_closed_and_discriminating() -> Result<(), String> {
        let complete = REVIEW_PR_REQUIRED_MARKERS
            .iter()
            .map(|marker| format!("- `{marker}`"))
            .collect::<Vec<_>>()
            .join("\n");
        let findings = review_pr_contract_findings(&complete);
        if !findings.is_empty() {
            return Err(format!(
                "complete review contract unexpectedly failed: {findings:?}"
            ));
        }

        let removed = REVIEW_PR_REQUIRED_MARKERS[3];
        let incomplete = complete.replace(&format!("- `{removed}`"), "");
        let findings = review_pr_contract_findings(&incomplete);
        let expected = vec![format!("is missing review contract marker `{removed}`")];
        if findings != expected {
            return Err(format!(
                "review contract omission should report only `{removed}`, got {findings:?}"
            ));
        }

        let duplicated = format!("{complete}\n- `{}`", REVIEW_PR_REQUIRED_MARKERS[0]);
        let findings = review_pr_contract_findings(&duplicated);
        let expected = vec![format!(
            "declares review contract marker `{}` 2 times",
            REVIEW_PR_REQUIRED_MARKERS[0]
        )];
        if findings != expected {
            return Err(format!(
                "review contract duplicate was not isolated: {findings:?}"
            ));
        }

        let unknown = format!("{complete}\n- `review_contract:invented_authority`");
        let findings = review_pr_contract_findings(&unknown);
        let expected = vec![
            "declares unknown review contract marker `review_contract:invented_authority`"
                .to_string(),
        ];
        if findings != expected {
            return Err(format!(
                "unknown review contract marker was not isolated: {findings:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn shared_finish_pr_routes_reject_missing_owner() {
        let complete = "../../../docs/PR_AUTOMATION.md#pr-body-admission-contract\n../../../docs/agent-context/review-conversations.md";
        assert!(shared_finish_pr_route_findings(complete).is_empty());
        let missing = complete.replace("../../../docs/agent-context/review-conversations.md", "");
        assert_eq!(shared_finish_pr_route_findings(&missing).len(), 1);
    }

    #[test]
    fn shared_review_conversation_routes_reject_transitive_provider_imports() {
        let neutral = "### Review conversation inventory\nUse [recipe](agent-context/review-conversations.md).\n## Other section\nProvider-specific references elsewhere are not this route.";
        assert!(shared_review_conversation_findings(neutral, "Read-only recipe.").is_empty());
        for provider_root in [".agents/skills", ".claude/skills"] {
            let redirected = neutral.replace(
                "(agent-context/review-conversations.md)",
                &format!("(../{provider_root}/finish-pr/references/review-conversations.md)"),
            );
            let findings = shared_review_conversation_findings(&redirected, "Read-only recipe.");
            assert_eq!(findings.len(), 2, "{findings:?}");
            let recipe =
                format!("Use [provider recipe](../../{provider_root}/finish-pr/SKILL.md).");
            let findings = shared_review_conversation_findings(neutral, &recipe);
            assert_eq!(findings.len(), 1, "{findings:?}");
            assert!(findings[0].contains("recipe imports provider-specific"));
        }
    }

    #[test]
    fn review_route_markers_are_closed_and_discriminating() -> Result<(), String> {
        let complete = [
            "- `review_route:build_candidate_to_review_pr`",
            "- `review_route:repair_returns_to_same_candidate`",
        ]
        .join("\n");
        let findings = review_route_findings("build-candidate", &complete);
        if !findings.is_empty() {
            return Err(format!(
                "complete build-candidate review route unexpectedly failed: {findings:?}"
            ));
        }

        let incomplete = complete.replace("- `review_route:build_candidate_to_review_pr`", "");
        let findings = review_route_findings("build-candidate", &incomplete);
        let expected = vec![
            "is missing review route marker `review_route:build_candidate_to_review_pr`"
                .to_string(),
        ];
        if findings != expected {
            return Err(format!(
                "review route omission did not isolate the required marker: {findings:?}"
            ));
        }

        let unknown = format!("{complete}\n- `review_route:parallel_reviewer_gate`");
        let findings = review_route_findings("build-candidate", &unknown);
        let expected = vec![
            "declares unknown review route marker `review_route:parallel_reviewer_gate`"
                .to_string(),
        ];
        if findings != expected {
            return Err(format!(
                "unknown review route marker was not isolated: {findings:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn architecture_map_tokens_are_closed_and_discriminating() -> Result<(), String> {
        let complete = REQUIRED_ARCHITECTURE_MODULES.join("\n");
        let findings = architecture_map_findings("AGENTS.md", &complete);
        if !findings.is_empty() {
            return Err(format!(
                "complete architecture map unexpectedly failed: {findings:?}"
            ));
        }

        let incomplete = complete.replace("`mcp`", "mcp");
        let findings = architecture_map_findings("AGENTS.md", &incomplete);
        let expected =
            vec!["architecture-map: AGENTS.md omits required module token `mcp`".to_string()];
        if findings != expected {
            return Err(format!(
                "architecture map omission should report only `mcp` without backticks, got {findings:?}"
            ));
        }

        if ARCHITECTURE_MAP_FILES != ["AGENTS.md", "CLAUDE.md", "docs/ARCHITECTURE.md"] {
            return Err(format!(
                "architecture map file set drifted: {ARCHITECTURE_MAP_FILES:?}"
            ));
        }
        for required in ["`mcp`", "`provider_contract`", "`agent`", "`config`"] {
            if !REQUIRED_ARCHITECTURE_MODULES.contains(&required) {
                return Err(format!("required architecture set omits {required}"));
            }
        }
        Ok(())
    }
}
