use super::*;
use std::path::Path;
use xtask::formal_evidence::{parse_json, read_bounded};

pub(super) fn parse_input(bytes: &[u8]) -> PlanResult<SelectionInput> {
    parse_json(bytes)
}

fn normalize_input(input: &mut SelectionInput) {
    input.claim_index.global_authority_paths.sort();
    for claim in &mut input.claim_index.claims {
        claim.owners.sort();
        claim.source_closure.sort();
        claim.authority_paths.sort();
        claim.subjects.sort();
        claim.limitations.sort();
    }
    for changed in &mut input.change_set.changes {
        changed.semantic_subjects.sort();
    }
    input
        .change_set
        .changes
        .sort_by(|left, right| left.path.cmp(&right.path));
    input.change_set.limitations.sort();
}

fn execute(args: &[String]) -> PlanResult<String> {
    let mut input_path = None;
    let mut format = OutputFormat::Json;
    let mut iterator = args.iter();
    while let Some(flag) = iterator.next() {
        let value = iterator
            .next()
            .ok_or_else(|| format!("{flag} requires a value; {USAGE}"))?;
        match flag.as_str() {
            "--input" => {
                require(input_path.is_none(), "--input may be supplied only once")?;
                input_path = Some(value);
            }
            "--format" => {
                format = match value.as_str() {
                    "json" => OutputFormat::Json,
                    "markdown" => OutputFormat::Markdown,
                    _ => return Err(format!("unknown format {value}; {USAGE}")),
                };
            }
            _ => return Err(format!("unknown argument {flag}; {USAGE}")),
        }
    }
    let path = input_path.ok_or_else(|| format!("--input is required; {USAGE}"))?;
    let bytes = read_bounded(Path::new(path), MAX_INPUT_BYTES, "input exceeds 4 MiB")?;
    let mut input = parse_input(&bytes)?;
    normalize_input(&mut input);
    let plan = plan(&input, sha256(&bytes))?;
    match format {
        OutputFormat::Json => {
            serde_json::to_string_pretty(&plan).map_err(|error| error.to_string())
        }
        OutputFormat::Markdown => Ok(render_markdown(&plan)),
    }
}

pub(super) fn entry() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        println!("{USAGE}");
        return std::process::ExitCode::SUCCESS;
    }
    match execute(&args) {
        Ok(output) => {
            println!("{output}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("formal-claim-plan: {error}");
            std::process::ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod normalization_tests {
    use super::*;

    #[test]
    fn normalization_sorts_unordered_projection_fields_without_reordering_members() {
        let members = vec![
            Member {
                pr_number: 2,
                head: "2".repeat(40),
            },
            Member {
                pr_number: 1,
                head: "1".repeat(40),
            },
        ];
        let mut input = SelectionInput {
            schema: "ripr.formal-claim-selection-input.v1".to_string(),
            repository: "example/repository".to_string(),
            claim_index: ClaimIndex {
                generation: "generation-1".to_string(),
                global_authority_paths: vec!["z/path".to_string(), "a/path".to_string()],
                claims: vec![ClaimIndexEntry {
                    claim_id: "example.claim".to_string(),
                    claim_generation: 1,
                    criticality: Criticality::Critical,
                    phase: Phase::AdmittedMergeGroup,
                    provider: "kani".to_string(),
                    route: ProviderRoute::Native,
                    owners: vec!["z::owner".to_string(), "a::owner".to_string()],
                    source_closure: vec!["z/source".to_string(), "a/source".to_string()],
                    authority_paths: vec!["z/authority".to_string(), "a/authority".to_string()],
                    subjects: vec!["z::subject".to_string(), "a::subject".to_string()],
                    limitations: vec!["z limitation".to_string(), "a limitation".to_string()],
                }],
            },
            change_set: ChangeSet {
                base: "3".repeat(40),
                group: "4".repeat(40),
                members: members.clone(),
                expected_registry_generation: "generation-1".to_string(),
                controller_generation: "controller-1".to_string(),
                producer_generation: "producer-1".to_string(),
                proof_profile: "kani-critical-v1".to_string(),
                classification_complete: true,
                changes: vec![
                    ChangedPath {
                        path: "z/change".to_string(),
                        impact: ImpactClass::FormalRelevant,
                        semantic_subjects: vec!["z::subject".to_string(), "a::subject".to_string()],
                    },
                    ChangedPath {
                        path: "a/change".to_string(),
                        impact: ImpactClass::FormalRelevant,
                        semantic_subjects: Vec::new(),
                    },
                ],
                limitations: vec!["z limitation".to_string(), "a limitation".to_string()],
            },
        };

        normalize_input(&mut input);

        assert_eq!(input.change_set.members, members);
        assert_eq!(
            input.claim_index.global_authority_paths,
            ["a/path".to_string(), "z/path".to_string()]
        );
        let claim = &input.claim_index.claims[0];
        assert_eq!(
            claim.owners,
            ["a::owner".to_string(), "z::owner".to_string()]
        );
        assert_eq!(
            claim.subjects,
            ["a::subject".to_string(), "z::subject".to_string()]
        );
        assert_eq!(
            input
                .change_set
                .changes
                .iter()
                .map(|changed| changed.path.as_str())
                .collect::<Vec<_>>(),
            ["a/change", "z/change"]
        );
        assert_eq!(
            input.change_set.changes[1].semantic_subjects,
            ["a::subject".to_string(), "z::subject".to_string()]
        );
    }
}
