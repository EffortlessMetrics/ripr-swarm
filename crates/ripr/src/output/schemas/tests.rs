#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{AGENT_ARTIFACT_SCHEMAS, VERIFICATION_EXECUTION_RESPONSE_SCHEMA_VERSION};
use std::collections::BTreeSet;

#[test]
fn registry_matches_live_agent_artifact_versions() {
    let expected = [
        ("artifact_identity", "1", "agent::artifact"),
        ("repo_exposure", "0.5", "output::repo_exposure"),
        ("repo_exposure_summary", "0.1", "output::repo_exposure"),
        (
            "analysis_outcome_artifact",
            "0.2",
            "app / app::analysis_outcome_artifact",
        ),
        ("agent_brief", "0.2", "output::agent_brief"),
        (
            "agent_seam_packet",
            "0.5",
            "app / output::agent_seam_packets",
        ),
        ("targeted_test_outcome", "0.1", "output::outcome"),
        ("agent_verify", "0.3", "output::outcome"),
        (
            "verification_execution_response",
            "1",
            "app::verification_execution",
        ),
        (
            "verification_execution_result",
            "1",
            "domain::verification_result / app::verification_execution",
        ),
        ("repair_attempt", "0.1", "app::repair_attempt"),
        ("agent_receipt", "0.5", "output::agent_receipt"),
        ("agent_workflow", "0.1", "app::agent_workflow"),
        ("agent_status", "0.1", "app::agent_status"),
        ("agent_review_summary", "0.1", "app::agent_review_summary"),
    ];

    assert_eq!(AGENT_ARTIFACT_SCHEMAS.len(), expected.len());
    let mut names = BTreeSet::new();
    for ((name, version, producer, history), expected_entry) in
        AGENT_ARTIFACT_SCHEMAS.iter().copied().zip(expected)
    {
        assert_eq!((name, version, producer), expected_entry);
        assert!(
            history.starts_with(&format!("{version}:")),
            "{name} history must start with current version {version}: {history}"
        );
        assert!(names.insert(name), "duplicate artifact name: {name}");
    }
}

#[test]
fn verification_execution_response_version_matches_private_producer() {
    const PREFIX: &str = "const RESPONSE_SCHEMA_VERSION: &str = \"";
    let producer_source = include_str!("../../app/verification_execution.rs");
    let producer_version = producer_source.lines().find_map(|line| {
        line.trim()
            .strip_prefix(PREFIX)
            .and_then(|value| value.strip_suffix("\";"))
    });

    assert_eq!(
        producer_version,
        Some(VERIFICATION_EXECUTION_RESPONSE_SCHEMA_VERSION),
        "verification-execution response version drifted from the central catalog"
    );
}

fn output_schema_doc() -> Result<String, String> {
    let path = crate::output::test_support::repo_root()?.join("docs/OUTPUT_SCHEMA.md");
    crate::output::test_support::read_file(&path)
}

fn command_to_version_table(doc: &str) -> Result<&str, String> {
    const HEADER: &str = "| Output | Field | Current value |";
    let start = doc.find(HEADER).ok_or_else(|| {
        "docs/OUTPUT_SCHEMA.md is missing the command-to-version table".to_string()
    })?;
    let table = &doc[start..];
    let end = table.find("\n\n").unwrap_or(table.len());
    Ok(&table[..end])
}

fn fenced_json_after(doc: &str, marker: &str) -> Result<serde_json::Value, String> {
    let after = doc
        .split_once(marker)
        .ok_or_else(|| format!("docs/OUTPUT_SCHEMA.md is missing marker {marker:?}"))?
        .1;
    let json = after
        .split_once("```json")
        .ok_or_else(|| format!("no json fence after {marker:?}"))?
        .1
        .split_once("```")
        .ok_or_else(|| format!("unclosed json fence after {marker:?}"))?
        .0;
    serde_json::from_str(json)
        .map_err(|err| format!("example after {marker:?} is not JSON: {err}\n{json}"))
}

fn prose_after_json_example<'a>(doc: &'a str, marker: &str) -> Result<&'a str, String> {
    let after = doc
        .split_once(marker)
        .ok_or_else(|| format!("docs/OUTPUT_SCHEMA.md is missing marker {marker:?}"))?
        .1;
    let after_fence = after
        .split_once("```json")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(_, rest)| rest)
        .ok_or_else(|| format!("no closed json fence after {marker:?}"))?;
    let end = after_fence.find("\n## ").unwrap_or(after_fence.len());
    Ok(&after_fence[..end])
}

fn unique_const_str(source: &'static str, name: &str) -> Result<&'static str, String> {
    let prefix = format!("const {name}: &str = \"");
    let mut found = None;
    for line in source.lines() {
        let Some(rest) = line.trim().strip_prefix(prefix.as_str()) else {
            continue;
        };
        let Some(value) = rest.strip_suffix("\";") else {
            return Err(format!("{name} is not a `&str` literal: {}", line.trim()));
        };
        if found.is_some() {
            return Err(format!("{name} is defined more than once"));
        }
        found = Some(value);
    }
    found.ok_or_else(|| format!("producer source is missing const {name}"))
}

fn unique_quoted_before_following_lines(
    source: &'static str,
    prefix: &str,
    following: &[&str],
) -> Result<&'static str, String> {
    let lines: Vec<&str> = source.lines().collect();
    let window = following.len() + 1;
    if lines.len() < window {
        return Err(format!(
            "producer source is shorter than assignment {prefix:?} plus {following:?}"
        ));
    }
    let mut found: Option<&str> = None;
    for start in 0..=lines.len() - window {
        let Some(rest) = lines[start].trim().strip_prefix(prefix) else {
            continue;
        };
        let follows = following.iter().enumerate().all(|(offset, needle)| {
            lines
                .get(start + 1 + offset)
                .is_some_and(|line| line.trim() == *needle)
        });
        if !follows {
            continue;
        }
        let Some((value, _)) = rest.split_once('"') else {
            return Err(format!(
                "producer assignment {prefix:?} is not a quoted literal: {}",
                lines[start].trim()
            ));
        };
        if value.is_empty() {
            return Err(format!(
                "producer assignment {prefix:?} has an empty version"
            ));
        }
        match found {
            Some(existing) if existing != value => {
                return Err(format!(
                    "producer assignment {prefix:?} before {following:?} matched conflicting versions {existing:?} and {value:?}"
                ));
            }
            Some(_) => {}
            None => found = Some(value),
        }
    }
    found.ok_or_else(|| format!("producer source is missing {prefix:?} followed by {following:?}"))
}

// The diff report names its version as a constant (#14067), so the
// producer value is read directly instead of parsed out of the source.
fn live_diff_report_schema_version() -> Result<&'static str, String> {
    Ok(crate::output::diff_report::DIFF_REPORT_SCHEMA_VERSION)
}

fn live_targeted_rerun_schema_version() -> Result<&'static str, String> {
    unique_const_str(
        include_str!("../../cli/rerun.rs"),
        "TARGETED_RERUN_SCHEMA_VERSION",
    )
}

fn live_repair_after_refusal_schema_version() -> Result<&'static str, String> {
    unique_const_str(
        include_str!("../../cli/commands/agent.rs"),
        "REPAIR_AFTER_REFUSAL_SCHEMA_VERSION",
    )
}

fn live_swarm_queue_schema_version() -> Result<&'static str, String> {
    unique_quoted_before_following_lines(
        include_str!("../agent_seam_packets.rs"),
        "\"schema_version\": \"",
        &["\"tool\": \"ripr\",", "\"report\": \"swarm-queue\","],
    )
}

fn live_cache_status_schema_version() -> Result<&'static str, String> {
    unique_const_str(
        include_str!("../../cli/commands/cache.rs"),
        "CACHE_STATUS_SCHEMA_VERSION",
    )
}

fn live_context_packet_dto_version() -> Result<&'static str, String> {
    unique_quoted_before_following_lines(
        include_str!("../../domain/context_packet.rs"),
        "version: \"",
        &["tool: \"ripr\","],
    )
}

#[test]
fn producer_version_extraction_rejects_missing_and_conflicting_literals() -> Result<(), String> {
    if unique_quoted_before_following_lines(
        "schema_version: \"0.1\",\nkind: \"other\",\n",
        "schema_version: \"",
        &["kind: \"ripr_diff\".to_string(),"],
    )
    .is_ok()
    {
        return Err("missing producer assignment must fail closed".into());
    }
    match unique_quoted_before_following_lines(
        concat!(
            "schema_version: \"0.1\",\n",
            "kind: \"ripr_diff\".to_string(),\n",
            "schema_version: \"0.2\",\n",
            "kind: \"ripr_diff\".to_string(),\n",
        ),
        "schema_version: \"",
        &["kind: \"ripr_diff\".to_string(),"],
    ) {
        Err(err) if err.contains("conflicting versions") => Ok(()),
        other => Err(format!(
            "conflicting producer literals must fail closed, got {other:?}"
        )),
    }
}

#[test]
fn command_version_table_names_live_public_outputs() -> Result<(), String> {
    let doc = output_schema_doc()?;
    let table = command_to_version_table(&doc)?;
    let required_rows = [
        (
            "`ripr context --json`",
            crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT,
            "output::json::context_packet::CONTEXT_PACKET_VERSION_CONTRACT",
        ),
        (
            "`ripr diff --json`",
            live_diff_report_schema_version()?,
            "crates/ripr/src/output/diff_report.rs DiffReport.schema_version",
        ),
        (
            "`ripr check --format repo-exposure-json`",
            crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
            "output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION",
        ),
        (
            "`ripr rerun --json`",
            live_targeted_rerun_schema_version()?,
            "cli::rerun::TARGETED_RERUN_SCHEMA_VERSION",
        ),
        (
            "`ripr agent brief`",
            crate::output::agent_brief::AGENT_BRIEF_SCHEMA_VERSION,
            "output::agent_brief::AGENT_BRIEF_SCHEMA_VERSION",
        ),
        (
            "repair_after_refusal",
            live_repair_after_refusal_schema_version()?,
            "cli::commands::agent::REPAIR_AFTER_REFUSAL_SCHEMA_VERSION",
        ),
        (
            "`ripr swarm queue --json`",
            live_swarm_queue_schema_version()?,
            "output::agent_seam_packets gap_record_queue_envelope_value",
        ),
        (
            "`ripr cache status --json`",
            live_cache_status_schema_version()?,
            "cli::commands::cache::CACHE_STATUS_SCHEMA_VERSION",
        ),
    ];
    for (command, version, owner) in required_rows {
        let row = table
            .lines()
            .find(|line| line.contains(command))
            .ok_or_else(|| format!("command-to-version table omits {command} ({owner})"))?;
        if !row.contains(&format!("`{version}`")) {
            return Err(format!(
                "{command} row must document producer version {version} from {owner}; got {row}"
            ));
        }
    }
    let context_renderer_version = crate::output::json::CONTEXT_PACKET_VERSION_CONTRACT;
    let context_dto_version = live_context_packet_dto_version()?;
    if context_renderer_version != context_dto_version {
        return Err(format!(
            "context packet renderer contract {context_renderer_version:?} must match ContextPacket::from_finding version {context_dto_version:?}"
        ));
    }
    Ok(())
}

#[test]
fn swarm_queue_example_matches_live_envelope_contract() -> Result<(), String> {
    let doc = output_schema_doc()?;
    let example = fenced_json_after(&doc, "The queue envelope is:")?;
    let live_version = live_swarm_queue_schema_version()?;
    if example
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        != Some(live_version)
    {
        return Err(format!(
            "swarm queue example must use live envelope version {live_version}, got {:?}",
            example.get("schema_version")
        ));
    }
    if example.get("report").and_then(serde_json::Value::as_str) != Some("swarm-queue") {
        return Err("swarm queue example is missing report swarm-queue".to_string());
    }

    let follow_on = prose_after_json_example(&doc, "The queue envelope is:")?;
    for field in [
        "`analysis_outcome`",
        "`analysis_outcome_error`",
        "`analysis_outcome_status`",
        "`assignment_policy`",
        "`must_not_infer`",
        "`source_currentness`",
    ] {
        if !follow_on.contains(field) {
            return Err(format!(
                "queue example follow-on must name omitted live field {field}"
            ));
        }
    }
    if !(follow_on.contains("defaults to `all`") && follow_on.contains("no language filter")) {
        return Err(format!(
            "queue docs must say --language defaults to all, with no language filter: {follow_on}"
        ));
    }
    if !(follow_on.contains("language_records_total") && follow_on.contains("--language rust")) {
        return Err(format!(
            "queue docs must say --language NAME narrows the queue and a non-matching name reports language_records_total 0: {follow_on}"
        ));
    }
    Ok(())
}

#[test]
fn corpus_consumer_versions_match_live_cache_identity() -> Result<(), String> {
    // These independently authored real-producer controls intentionally pin
    // an expected generation. Bind both pins to the producer here so a
    // cache bump cannot silently leave one consumer behind. Historical and
    // unsupported-version negatives remain outside this current inventory.
    for (consumer, source) in [
        (
            "xtask projection",
            include_str!("../../../../../xtask/src/tests/rust_corpus_projection.rs"),
        ),
        (
            "LSP currentness",
            include_str!("../../../tests/lsp_lifecycle/gap_corpus_currentness.rs"),
        ),
    ] {
        let expected = unique_const_str(source, "CURRENT_CORPUS_CACHE_SCHEMA_VERSION")?;
        let live = crate::analysis::seam_cache::CACHE_SCHEMA_VERSION;
        if expected != live {
            return Err(format!(
                "{consumer} must track live corpus generation {live}, got {expected}"
            ));
        }
    }
    Ok(())
}

#[test]
fn rerun_example_nested_versions_match_live_cache_identity() -> Result<(), String> {
    let doc = output_schema_doc()?;
    let example = fenced_json_after(&doc, "targeted-rerun receipt shape:")?;
    let live_version = live_targeted_rerun_schema_version()?;
    if example
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        != Some(live_version)
    {
        return Err(format!(
            "rerun example must keep top-level schema {live_version}"
        ));
    }
    let cache = example
        .get("cache")
        .ok_or_else(|| "rerun example missing cache".to_string())?;
    if cache
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        != Some(crate::analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION)
    {
        return Err(format!(
            "cache.schema_version must track FILE_FACT_CACHE_SCHEMA_VERSION {}, got {:?}",
            crate::analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION,
            cache.get("schema_version")
        ));
    }
    let fingerprint = cache
        .get("input_fingerprint")
        .ok_or_else(|| "rerun example missing cache.input_fingerprint".to_string())?;
    if fingerprint
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        != Some(crate::analysis::seam_cache::CACHE_SCHEMA_VERSION)
    {
        return Err(format!(
            "input_fingerprint.schema_version must track CACHE_SCHEMA_VERSION {}, got {:?}",
            crate::analysis::seam_cache::CACHE_SCHEMA_VERSION,
            fingerprint.get("schema_version")
        ));
    }
    // This clean-build example includes the compiled language features,
    // independently of the feature set used to execute this test.
    let analyzer_version = fingerprint
        .get("analyzer_version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    validate_clean_analyzer_example(analyzer_version)?;

    let follow_on = prose_after_json_example(&doc, "targeted-rerun receipt shape:")?;
    if !(follow_on.contains("cache.schema_version")
        && follow_on.contains("input_fingerprint.schema_version")
        && follow_on.contains("opaque")
        && follow_on.contains("top-level"))
    {
        return Err(format!(
            "rerun docs must say nested cache identity versions move and are opaque to report dispatch: {follow_on}"
        ));
    }
    Ok(())
}

fn validate_clean_analyzer_example(identity: &str) -> Result<(), String> {
    let invalid =
        || format!("invalid clean-build analyzer identity in rerun example: {identity:?}");
    let (source, languages) = identity
        .strip_prefix(concat!(env!("CARGO_PKG_VERSION"), "+"))
        .and_then(|source| source.split_once("+languages:"))
        .ok_or_else(invalid)?;
    let (commit, linked) = source
        .split_once("+linked-languages-v1:")
        .ok_or_else(invalid)?;
    if linked.len() != 5 || !linked.bytes().all(|bit| matches!(bit, b'0' | b'1')) {
        return Err(invalid());
    }
    if !crate::build_commit_record::is_full_commit_id(commit) {
        return Err(invalid());
    }
    let languages = languages.strip_suffix("+preview:go").unwrap_or(languages);
    let mut fields = languages.split(',');
    for name in ["rust", "typescript", "python", "perl"] {
        let bit = fields
            .next()
            .and_then(|field| field.strip_prefix(name))
            .and_then(|field| field.strip_prefix('='));
        if !matches!(bit, Some("0" | "1")) {
            return Err(invalid());
        }
    }
    if fields.next().is_some() {
        return Err(invalid());
    }
    Ok(())
}

#[test]
fn rerun_example_analyzer_identity_accepts_language_feature_sets() -> Result<(), String> {
    for commit in ["a".repeat(40), "b".repeat(64)] {
        for bits in 0u8..16 {
            let identity = format!(
                "{}+{commit}+linked-languages-v1:11110+languages:rust={},typescript={},python={},perl={}",
                env!("CARGO_PKG_VERSION"),
                bits & 1,
                (bits >> 1) & 1,
                (bits >> 2) & 1,
                (bits >> 3) & 1,
            );
            validate_clean_analyzer_example(&identity)?;
            validate_clean_analyzer_example(&format!("{identity}+preview:go"))?;
        }
    }
    Ok(())
}

#[test]
fn rerun_example_analyzer_identity_rejects_malformed_formats() {
    let source = format!("{}+{}", env!("CARGO_PKG_VERSION"), "a".repeat(40));
    let suffix = "+languages:rust=1,typescript=1,python=1,perl=0";
    for linked in [
        "",
        "+linked-languages-v1:1111",
        "+linked-languages-v1:11112",
        "+linked-languages-v1:111100",
        "+linked-languages-v2:11110",
    ] {
        assert!(validate_clean_analyzer_example(&format!("{source}{linked}{suffix}")).is_err());
    }
    let source = format!("{source}+linked-languages-v1:11110");
    for suffix in [
        "",
        "+languages:",
        "+languages:rust=1,typescript=1,python=1",
        "+languages:rust=1,typescript=1,python=1,perl=2",
        "+languages:rust=1,typescript=1,python=1,perl=true",
        "+languages:rust=1,typescript=1,python=1,perl=01",
        "+languages:typescript=1,rust=1,python=1,perl=0",
        "+languages:rust=1,typescript=1,python=1,perl=0,perl=1",
        "+languages:rust=1,typescript=1,python=1,perl=0,",
        "+languages:rust=1,typescript=1,python=1,perl=0+extra",
        "+languages:rust=1,typescript=1,python=1,perl=0+preview:Go",
        "+languages:rust=1,typescript=1,python=1,perl=0+preview:go+preview:go",
    ] {
        assert!(validate_clean_analyzer_example(&format!("{source}{suffix}")).is_err());
    }
    let suffix = format!("+linked-languages-v1:11110{suffix}");
    for source in [
        "wrong-package-version+aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        format!("{}+abc123", env!("CARGO_PKG_VERSION")),
        format!("{}+{}", env!("CARGO_PKG_VERSION"), "g".repeat(40)),
    ] {
        assert!(validate_clean_analyzer_example(&format!("{source}{suffix}")).is_err());
    }
}

#[test]
fn cache_status_docs_name_live_status_field_contract() -> Result<(), String> {
    let doc = output_schema_doc()?;
    let start = doc
        .find("`ripr cache status --json` (schema")
        .ok_or_else(|| {
            "cache-status field contract must appear beside the version table".to_string()
        })?;
    let window = doc
        .get(start..)
        .and_then(|rest| rest.get(..2000))
        .unwrap_or(&doc[start..]);
    for status in ["ok", "not_found", "partial", "unavailable"] {
        if !window.contains(&format!("`{status}`")) {
            return Err(format!(
                "cache-status field contract must document status {status} from inspect_cache_dir: {window}"
            ));
        }
    }
    for field in ["`cache_dir`", "`entry_count`", "`total_size_bytes`"] {
        if !window.contains(field) {
            return Err(format!("cache-status field contract must document {field}"));
        }
    }
    Ok(())
}

#[test]
fn check_output_doc_separates_internal_schema_gate_from_consumer_tolerance() -> Result<(), String> {
    let doc = output_schema_doc()?;
    const SECTION: &str = "## Check Output";
    let section = doc
        .split_once(SECTION)
        .ok_or_else(|| format!("docs/OUTPUT_SCHEMA.md is missing {SECTION}"))?
        .1;
    let end = section.find("\n## ").unwrap_or(section.len());
    let check_output = &section[..end];
    const MISLEADING: &str = "Unknown top-level fields are rejected by the verification contract";
    if check_output.contains(MISLEADING) {
        return Err(format!(
            "check output contract must not tell external consumers to reject unknown fields: found {MISLEADING:?}"
        ));
    }
    for required in [
        "cargo xtask check-verification-contracts",
        "External consumers (CI, editor integrations, and coding agents)",
        "tolerate unknown top-level and nested fields",
        "`test_harnesses`",
    ] {
        if !check_output.contains(required) {
            return Err(format!(
                "check output contract must document consumer tolerance ({required:?})"
            ));
        }
    }
    Ok(())
}
