use super::*;
use std::fs::File;
use std::io::Read;
use std::path::Path;

struct UniqueJson(serde_json::Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueJson;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("JSON without duplicate object keys")
            }

            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|number| UniqueJson(number.into()))
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson(serde_json::Value::Null))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueJson(value)) = sequence.next_element()? {
                    values.push(value);
                }
                Ok(UniqueJson(values.into()))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some((key, UniqueJson(value))) = map.next_entry::<String, UniqueJson>()? {
                    if values.insert(key.clone(), value).is_some() {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate JSON key: {key}"
                        )));
                    }
                }
                Ok(UniqueJson(values.into()))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// Derived decoders also accept an array as a struct's positional fields and a
/// `{"variant": null}` map as a unit enum. The input schema allows neither, so
/// every supplied value must keep the JSON kind the decoded document writes.
fn require_declared_kinds(
    supplied: &serde_json::Value,
    decoded: &serde_json::Value,
) -> PlanResult<()> {
    use serde_json::Value;
    require(
        std::mem::discriminant(supplied) == std::mem::discriminant(decoded),
        "input uses a JSON encoding the selection-input schema does not allow",
    )?;
    match (supplied, decoded) {
        (Value::Object(supplied), Value::Object(decoded)) => {
            for (key, value) in supplied {
                let decoded = decoded
                    .get(key)
                    .ok_or_else(|| format!("unrecognized input field {key}"))?;
                require_declared_kinds(value, decoded)?;
            }
        }
        (Value::Array(supplied), Value::Array(decoded)) => {
            for (value, decoded) in supplied.iter().zip(decoded) {
                require_declared_kinds(value, decoded)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn parse_input(bytes: &[u8]) -> PlanResult<SelectionInput> {
    let UniqueJson(value) = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let input: SelectionInput =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let decoded = serde_json::to_value(&input).map_err(|error| error.to_string())?;
    require_declared_kinds(&value, &decoded)?;
    Ok(input)
}

fn read_input(path: &Path) -> PlanResult<Vec<u8>> {
    let metadata =
        std::fs::metadata(path).map_err(|error| format!("inspect {}: {error}", path.display()))?;
    require(metadata.is_file(), "input must be a regular file")?;
    let file = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    require(
        u64::try_from(bytes.len()).map_err(|error| error.to_string())? <= MAX_INPUT_BYTES,
        "input exceeds 4 MiB",
    )?;
    Ok(bytes)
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
    let bytes = read_input(Path::new(path))?;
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
