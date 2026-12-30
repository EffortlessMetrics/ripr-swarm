//! Output-edge properties over real analysis results (#12919).
//!
//! `check-static-language` scans tracked source text; it cannot see what the
//! renderers emit for an arbitrary analysis result. These properties generate
//! small Rust workspaces and changed-predicate diffs, run the production
//! `check` path, and assert three contracts on the bytes the renderers write:
//!
//! 1. every renderer (human, full human, JSON, GitHub, SARIF, context packet)
//!    uses only the static class vocabulary and none of the runtime-outcome
//!    words owned by `check-static-language`;
//! 2. finding ids are unique within a run and stable under reordering the diff
//!    and under unrelated line shifts;
//! 3. JSON and json-terse output validate against the committed
//!    `check.schema.json` and the finding shape pins below, and `sarif`,
//!    `sarif-compact`, `repo-sarif` and `repo-sarif-compact` output validates
//!    against both the normative OASIS SARIF 2.1.0 schema retained at
//!    `xtask/tests/fixtures/sarif-2.1.0/` and the GitHub code-scanning
//!    envelope subset below, all checked by the same repository validator.
//!
//! Coverage is per renderer: JSON and SARIF get the word scan and a schema
//! check, and the class vocabulary check reads `json` and `sarif`; human,
//! full human, GitHub and the context packet get only the forbidden-word scan
//! (no schema is asserted for them). SARIF refusal documents and documents
//! cut by `RIPR_SARIF_RESULTS_BYTES` are not rendered from the generated
//! workspaces; the real binary produces them in
//! `refusal_and_byte_bounded_sarif_validate_against_oasis_schema`. The envelope
//! subset does not set `additionalProperties: false`; the OASIS schema does,
//! so unexpected extra SARIF fields are rejected there.
//! Every committed `fixtures/*/expected/sarif.json` golden is also validated
//! against the OASIS schema.
//!
//! The forbidden-word list and word matcher are the gate's own
//! (`forbidden_static_terms`, `no_panic::contains_word`), not a copy.

use crate::exact_schema_json;
use crate::verification_contracts::validate_exact_value_against_schema;
use proptest::prelude::*;
use ripr::config::RiprConfig;
use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The seven static classes, matched exhaustively so a new class breaks this
/// build until the vocabulary property is reviewed.
fn static_class_vocabulary() -> BTreeSet<&'static str> {
    [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ]
    .into_iter()
    .inspect(|class| match class {
        ExposureClass::Exposed
        | ExposureClass::WeaklyExposed
        | ExposureClass::ReachableUnrevealed
        | ExposureClass::NoStaticPath
        | ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => {}
    })
    .map(|class| class.as_str())
    .collect()
}

/// One generated function: a predicate boundary the diff moves from `>` to
/// `>=`, with or without a test that pins the boundary exactly.
#[derive(Clone, Debug)]
struct FnSpec {
    threshold: u8,
    then_value: u8,
    else_value: u8,
    pinned: bool,
}

/// One generated source file holding several functions.
#[derive(Clone, Debug)]
struct FileSpec {
    fns: Vec<FnSpec>,
}

fn fn_spec() -> impl Strategy<Value = FnSpec> {
    (1u8..50, 1u8..50, 51u8..100, any::<bool>()).prop_map(
        |(threshold, then_value, else_value, pinned)| FnSpec {
            threshold,
            then_value,
            else_value,
            pinned,
        },
    )
}

fn workspace_spec() -> impl Strategy<Value = Vec<FileSpec>> {
    prop::collection::vec(
        prop::collection::vec(fn_spec(), 1..4).prop_map(|fns| FileSpec { fns }),
        1..4,
    )
}

/// A generated workspace plus the unified diff that changes every boundary.
struct Workspace {
    files: Vec<(String, String)>,
    /// One diff section per file, in file order; callers permute them.
    sections: Vec<String>,
}

/// `lead` unrelated comment lines precede the code, shifting every line.
fn build_workspace(specs: &[FileSpec], lead: usize) -> Workspace {
    let mut files = Vec::new();
    let mut sections = Vec::new();
    let mut lib = String::new();
    for (file_index, spec) in specs.iter().enumerate() {
        let path = format!("src/m{file_index}.rs");
        lib.push_str(&format!("pub mod m{file_index};\n"));
        let mut lines: Vec<String> = (0..lead)
            .map(|n| format!("// unrelated note {n}"))
            .collect();
        let mut hunks = String::new();
        let mut tests = String::from("#[cfg(test)]\nmod tests {\n    use super::*;\n");
        for (fn_index, f) in spec.fns.iter().enumerate() {
            let name = format!("f{file_index}_{fn_index}");
            lines.push(format!("pub fn {name}(x: i32) -> i32 {{"));
            let line_no = lines.len() + 1;
            let new = format!("    if x >= {} {{", f.threshold);
            let old = format!("    if x > {} {{", f.threshold);
            lines.push(new.clone());
            lines.push(format!("        {}", f.then_value));
            lines.push("    } else {".to_string());
            lines.push(format!("        {}", f.else_value));
            lines.push("    }".to_string());
            lines.push("}".to_string());
            lines.push(String::new());
            hunks.push_str(&format!(
                "@@ -{line_no},1 +{line_no},1 @@\n-{old}\n+{new}\n"
            ));
            let assertion = if f.pinned {
                format!("assert_eq!({name}({}), {});", f.threshold, f.then_value)
            } else {
                format!("assert!({name}({}) > 0);", f.threshold + 1)
            };
            tests.push_str(&format!(
                "    #[test]\n    fn {name}_checked() {{\n        {assertion}\n    }}\n"
            ));
        }
        tests.push_str("}\n");
        let mut source = lines.join("\n");
        source.push('\n');
        source.push_str(&tests);
        files.push((path.clone(), source));
        sections.push(format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunks}"
        ));
    }
    files.push(("src/lib.rs".to_string(), lib));
    files.push((
        "Cargo.toml".to_string(),
        "[package]\nname = \"output_props\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n"
            .to_string(),
    ));
    Workspace { files, sections }
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-output-props-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The production check result and every renderer's bytes for it.
struct Rendered {
    root: PathBuf,
    output: ripr::CheckOutput,
    by_format: Vec<(&'static str, String)>,
}

fn analyze(workspace: &Workspace, order: &[usize]) -> Result<Rendered, String> {
    let scratch = Scratch::create()?;
    for (path, contents) in &workspace.files {
        std::fs::write(scratch.0.join(path), contents).map_err(|error| error.to_string())?;
    }
    let diff: String = order
        .iter()
        .map(|index| workspace.sections[*index].as_str())
        .collect();
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut by_format = Vec::new();
    for (name, format) in [
        ("human", OutputFormat::Human),
        ("human_full", OutputFormat::HumanFull),
        ("json", OutputFormat::Json),
        ("github", OutputFormat::Github),
        ("sarif", OutputFormat::Sarif),
        ("sarif_compact", OutputFormat::SarifCompact),
        ("repo_sarif", OutputFormat::RepoSarif),
        ("repo_sarif_compact", OutputFormat::RepoSarifCompact),
        ("json_terse", OutputFormat::JsonTerse),
    ] {
        by_format.push((name, render_check(&output, &format)?));
    }
    let config = RiprConfig::default();
    for finding in &output.findings {
        by_format.push((
            "packet",
            ripr::output::json::render_context_packet(finding, 3, &config, &scratch.0),
        ));
    }
    Ok(Rendered {
        root: scratch.0.clone(),
        output,
        by_format,
    })
}

fn rendered_text<'a>(rendered: &'a Rendered, format: &str) -> Result<&'a str, String> {
    rendered
        .by_format
        .iter()
        .find(|(name, _)| *name == format)
        .map(|(_, text)| text.as_str())
        .ok_or_else(|| format!("no {format} render"))
}

/// Property 1: no runtime-outcome word in any renderer's output, and every
/// class token in structured output is in the static vocabulary.
fn check_vocabulary(rendered: &Rendered, forbidden: &[String]) -> Result<(), String> {
    let vocabulary = static_class_vocabulary();
    let root = rendered.root.display().to_string().to_ascii_lowercase();
    for (format, text) in &rendered.by_format {
        // The scratch root is an absolute temp path the analysis echoes; it
        // is not renderer vocabulary, so strip it before matching words.
        let lower = text.to_ascii_lowercase().replace(&root, "");
        for term in forbidden {
            if crate::no_panic::contains_word(&lower, term) {
                return Err(format!(
                    "{format} output contains forbidden word `{term}`:\n{text}"
                ));
            }
        }
    }
    let value: Value = serde_json::from_str(rendered_text(rendered, "json")?)
        .map_err(|error| error.to_string())?;
    for finding in value["findings"].as_array().into_iter().flatten() {
        let class = finding["classification"].as_str().unwrap_or("<missing>");
        if !vocabulary.contains(class) {
            return Err(format!(
                "json classification `{class}` is outside the vocabulary"
            ));
        }
    }
    let sarif: Value = serde_json::from_str(rendered_text(rendered, "sarif")?)
        .map_err(|error| error.to_string())?;
    for result in sarif["runs"][0]["results"].as_array().into_iter().flatten() {
        let rule = result["ruleId"].as_str().unwrap_or("<missing>");
        let Some(class) = rule.strip_prefix("ripr.finding.") else {
            return Err(format!("sarif ruleId `{rule}` is not a finding rule"));
        };
        if !vocabulary.contains(class) {
            return Err(format!(
                "sarif ruleId class `{class}` is outside the vocabulary"
            ));
        }
    }
    for finding in &rendered.output.findings {
        if !vocabulary.contains(finding.class.as_str()) {
            return Err(format!(
                "domain class `{}` is outside the vocabulary",
                finding.class.as_str()
            ));
        }
    }
    Ok(())
}

/// Property 2: ids are unique within the run, in the domain findings and in
/// the JSON render.
fn check_unique_ids(rendered: &Rendered) -> Result<BTreeMap<String, String>, String> {
    // id -> location-independent payload (class, family, delta, expression),
    // so stability compares what each id means, not only the id set.
    let mut seen = BTreeMap::new();
    for finding in &rendered.output.findings {
        let payload = format!(
            "{}|{:?}|{:?}|{}",
            finding.class.as_str(),
            finding.probe.family,
            finding.probe.delta,
            finding.probe.expression
        );
        if seen.insert(finding.id.clone(), payload).is_some() {
            return Err(format!("duplicate finding id `{}`", finding.id));
        }
    }
    let value: Value = serde_json::from_str(rendered_text(rendered, "json")?)
        .map_err(|error| error.to_string())?;
    let json_ids: Vec<&str> = value["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["id"].as_str())
        .collect();
    let json_set: BTreeSet<&str> = json_ids.iter().copied().collect();
    if json_set.len() != json_ids.len() {
        return Err(format!("duplicate id in JSON findings: {json_ids:?}"));
    }
    Ok(seen)
}

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative)
}

fn validate(value_text: &str, schema: &exact_schema_json::Value) -> Result<(), String> {
    let value = exact_schema_json::parse(value_text.as_bytes())?;
    let mut violations = Vec::new();
    validate_exact_value_against_schema(&value, schema, schema, "$".to_string(), &mut violations);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations.join("\n"))
    }
}

/// Normative OASIS SARIF 2.1.0 (errata01) schema, retained value for value with
/// its provenance in the sibling README.
const OASIS_SARIF_SCHEMA_PATH: &str = "xtask/tests/fixtures/sarif-2.1.0/sarif-schema-2.1.0.json";

fn oasis_sarif_schema() -> Result<exact_schema_json::Value, String> {
    let path = repo_path(OASIS_SARIF_SCHEMA_PATH);
    let bytes =
        std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    exact_schema_json::parse(&bytes)
}

/// The SARIF 2.1.0 envelope contract GitHub code scanning consumes. This is
/// a subset of the OASIS schema that pins the fields code scanning requires
/// (for example a non-empty `ruleId` and `message.text`), which the OASIS
/// schema leaves optional.
const SARIF_ENVELOPE_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["version", "runs"],
  "properties": {
    "version": { "const": "2.1.0" },
    "runs": {
      "type": "array",
      "minItems": 1,
      "items": {
        "type": "object",
        "required": ["tool", "results"],
        "properties": {
          "tool": {
            "type": "object",
            "required": ["driver"],
            "properties": {
              "driver": {
                "type": "object",
                "required": ["name"],
                "properties": { "name": { "type": "string", "minLength": 1 } }
              }
            }
          },
          "results": {
            "type": "array",
            "items": {
              "type": "object",
              "required": ["ruleId", "message"],
              "properties": {
                "ruleId": { "type": "string", "minLength": 1 },
                "level": { "enum": ["none", "note", "warning", "error"] },
                "message": {
                  "type": "object",
                  "required": ["text"],
                  "properties": { "text": { "type": "string", "minLength": 1 } }
                },
                "locations": { "type": "array" }
              }
            }
          }
        }
      }
    }
  }
}"##;

/// Property 3: committed JSON schema plus the SARIF envelope.
fn check_schemas(rendered: &Rendered) -> Result<(), String> {
    let path = repo_path("schemas/ripr/check.schema.json");
    let bytes =
        std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let check_schema = exact_schema_json::parse(&bytes)?;
    let full_pins = finding_shape_pins(false)?;
    let terse_pins = finding_shape_pins(true)?;
    for format in ["json", "json_terse"] {
        let text = rendered_text(rendered, format)?;
        validate(text, &check_schema)
            .map_err(|error| format!("{format} does not match check.schema.json:\n{error}"))?;
        let pins = if format == "json_terse" {
            &terse_pins
        } else {
            &full_pins
        };
        validate(text, pins).map_err(|error| {
            format!("{format} drifted from the pinned finding sub-object shapes:\n{error}")
        })?;
    }
    let oasis = oasis_sarif_schema()?;
    let sarif_schema = exact_schema_json::parse(SARIF_ENVELOPE_SCHEMA.as_bytes())?;
    for format in ["sarif", "sarif_compact", "repo_sarif", "repo_sarif_compact"] {
        let sarif = rendered_text(rendered, format)?;
        validate(sarif, &oasis)
            .map_err(|error| format!("{format} does not match the OASIS 2.1.0 schema:\n{error}"))?;
        validate(sarif, &sarif_schema)
            .map_err(|error| format!("{format} does not match the 2.1.0 envelope:\n{error}"))?;
    }
    Ok(())
}

/// Producer-side shape pins for the finding sub-objects that the published
/// `check.schema.json` (schema `0.2`) still declares as open objects:
/// `related_tests` rows (including the json-terse `table_row` form and the
/// `related_test_table` cores), `canonical_gap`, `flow_sinks`,
/// `missing_discriminators[].flow_sink` and `assertion_texts` (#17426).
///
/// Closing them in the published schema is a breaking edit that
/// `check-verification-contracts` only accepts with a `schema_version` bump,
/// so the published contract stays as it is until that bump. These pins hold
/// the producer to the shapes `docs/OUTPUT_SCHEMA.md` documents, so a renamed
/// or retyped field fails here instead of reaching consumers unnoticed. They
/// mirror `related_test_json`, `canonical_gap_json` and `flow_sink_json` in
/// `crates/ripr/src/output/json/report.rs`. `canonical_gap.owner` may be
/// empty: the Perl preview projection emits `""` for an unnamed owner.
const FINDING_SHAPE_PINS_TEMPLATE: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "properties": {
    "findings": { "type": "array", "items": { "$ref": "#/$defs/finding" } },
    "related_test_table": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "name": { "type": "string", "minLength": 1 },
          "file": { "type": "string", "minLength": 1 },
          "line": { "type": "integer", "minimum": 1 },
          "oracle": { "type": "string" },
          "oracle_kind": { "type": "string", "minLength": 1 },
          "oracle_strength": { "type": "string", "minLength": 1 }
        }
      }
    },
    "observed_value_table": {
      "type": "array",
      "items": { "$ref": "#/$defs/value_fact" }
    },
    "flow_sink_table": {
      "type": "array",
      "items": { "$ref": "#/$defs/flow_sink" }
    }
  },
  "$defs": {
    "finding": {
      "type": "object",
      "properties": {
        "related_tests": { "type": "array", "items": { "$ref": "#/$defs/related_test" } },
        "canonical_gap": { "$ref": "#/$defs/canonical_gap" },
        "flow_sinks": { "type": "array", "items": @FLOW_SINK_ITEMS@ },
        "observed_values": { "type": "array", "items": @OBSERVED_VALUE_ITEMS@ },
        "assertion_texts": { "type": "object", "additionalProperties": { "type": "string" } },
        "missing_discriminators": {
          "type": "array",
          "items": { "$ref": "#/$defs/missing_discriminator" }
        },
        "activation": {
          "type": "object",
          "properties": {
            "missing_discriminators": {
              "type": "array",
              "items": { "$ref": "#/$defs/missing_discriminator" }
            },
            "observed_values": { "type": "array", "items": @OBSERVED_VALUE_ITEMS@ }
          }
        }
      }
    },
    "missing_discriminator": {
      "type": "object",
      "properties": {
        "flow_sink": { "anyOf": [{ "type": "null" }, { "$ref": "#/$defs/flow_sink" }] }
      }
    },
    "value_fact": {
      "type": "object",
      "required": ["line", "value", "context"],
      "properties": {
        "line": { "type": "integer", "minimum": 1 },
        "value": { "type": "string", "minLength": 1 },
        "context": { "type": "string", "minLength": 1 }
      }
    },
    "related_test": {
      "type": "object",
      "additionalProperties": false,
      "anyOf": [
        { "required": ["name", "file", "line", "oracle", "oracle_kind", "oracle_strength"] },
        { "required": ["table_row"] }
      ],
      "properties": {
        "name": { "type": "string", "minLength": 1 },
        "file": { "type": "string", "minLength": 1 },
        "line": { "type": "integer", "minimum": 1 },
        "oracle": { "type": "string" },
        "oracle_kind": { "type": "string", "minLength": 1 },
        "oracle_strength": { "type": "string", "minLength": 1 },
        "relation_reason": { "type": "string", "minLength": 1 },
        "relation_confidence": { "type": "string", "minLength": 1 },
        "miss": { "type": "string", "minLength": 1 },
        "why": { "type": "string", "minLength": 1 },
        "table_row": { "type": "integer", "minimum": 0 }
      }
    },
    "canonical_gap": {
      "type": "object",
      "additionalProperties": false,
      "required": ["id", "language", "file", "owner", "behavior_kind", "probe_kind", "normalized_discriminator"],
      "properties": {
        "id": { "type": "string", "minLength": 1 },
        "language": { "type": "string", "minLength": 1 },
        "file": { "type": "string", "minLength": 1 },
        "owner": { "type": "string" },
        "behavior_kind": { "type": "string", "minLength": 1 },
        "probe_kind": { "type": "string", "minLength": 1 },
        "normalized_discriminator": { "type": "string", "minLength": 1 }
      }
    },
    "flow_sink": {
      "type": "object",
      "additionalProperties": false,
      "required": ["kind", "text", "line"],
      "properties": {
        "kind": { "type": "string", "minLength": 1 },
        "text": { "type": "string" },
        "line": { "type": "integer", "minimum": 1 }
      }
    }
  }
}"##;

const STRICT_FLOW_SINK_ITEMS: &str = "{ \"$ref\": \"#/$defs/flow_sink\" }";
const TERSE_FLOW_SINK_ITEMS: &str = "{ \"anyOf\": [{ \"$ref\": \"#/$defs/flow_sink\" }, { \"type\": \"integer\", \"minimum\": 0 }] }";
const STRICT_OBSERVED_VALUE_ITEMS: &str = "{ \"$ref\": \"#/$defs/value_fact\" }";
const TERSE_OBSERVED_VALUE_ITEMS: &str = "{ \"anyOf\": [{ \"$ref\": \"#/$defs/value_fact\" }, { \"type\": \"integer\", \"minimum\": 0 }] }";

/// The strict pins keep full JSON rows as objects; the terse variant admits
/// only the documented integer table references in the two indexed surfaces.
fn finding_shape_pins(terse_references: bool) -> Result<exact_schema_json::Value, String> {
    let (flow_sinks, observed_values) = if terse_references {
        (TERSE_FLOW_SINK_ITEMS, TERSE_OBSERVED_VALUE_ITEMS)
    } else {
        (STRICT_FLOW_SINK_ITEMS, STRICT_OBSERVED_VALUE_ITEMS)
    };
    let text = FINDING_SHAPE_PINS_TEMPLATE
        .replace("@FLOW_SINK_ITEMS@", flow_sinks)
        .replace("@OBSERVED_VALUE_ITEMS@", observed_values);
    if text.contains('@') {
        return Err("finding shape pin template has an unsubstituted surface".to_string());
    }
    exact_schema_json::parse(text.as_bytes())
}

/// Every committed `ripr check` JSON golden must also meet the finding shape
/// pins, so a golden re-bless cannot carry a renamed finding field past them.
#[test]
fn committed_check_goldens_meet_the_finding_shape_pins() -> Result<(), String> {
    let pins = finding_shape_pins(false)?;
    let fixtures = repo_path("fixtures");
    let entries = std::fs::read_dir(&fixtures)
        .map_err(|error| format!("read {}: {error}", fixtures.display()))?;
    let (mut checked, mut related_rows) = (0usize, 0usize);
    let mut failures = Vec::new();
    for entry in entries {
        let golden = entry
            .map_err(|error| format!("read {}: {error}", fixtures.display()))?
            .path()
            .join("expected")
            .join("check.json");
        if !golden.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&golden)
            .map_err(|error| format!("read {}: {error}", golden.display()))?;
        checked += 1;
        related_rows += text.matches("\"oracle_strength\"").count();
        if let Err(error) = validate(&text, &pins) {
            failures.push(format!("{}:\n{error}", golden.display()));
        }
    }
    // A vacuous pass over an empty or row-free corpus proves nothing.
    if checked < 100 || related_rows == 0 {
        return Err(format!(
            "only {checked} check goldens with {related_rows} related-test rows under {}",
            fixtures.display()
        ));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Every committed SARIF golden must be a valid OASIS SARIF 2.1.0 log and
/// meet the code-scanning envelope, so a golden re-bless cannot encode a
/// SARIF document the upload would reject.
#[test]
fn committed_sarif_goldens_validate_against_oasis_schema() -> Result<(), String> {
    let oasis = oasis_sarif_schema()?;
    let envelope = exact_schema_json::parse(SARIF_ENVELOPE_SCHEMA.as_bytes())?;
    let fixtures = repo_path("fixtures");
    let entries = std::fs::read_dir(&fixtures)
        .map_err(|error| format!("read {}: {error}", fixtures.display()))?;
    let mut checked = 0usize;
    let mut failures = Vec::new();
    for entry in entries {
        let golden = entry
            .map_err(|error| format!("read {}: {error}", fixtures.display()))?
            .path()
            .join("expected")
            .join("sarif.json");
        if !golden.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&golden)
            .map_err(|error| format!("read {}: {error}", golden.display()))?;
        checked += 1;
        for (name, schema) in [
            ("OASIS 2.1.0 schema", &oasis),
            ("2.1.0 envelope", &envelope),
        ] {
            if let Err(error) = validate(&text, schema) {
                failures.push(format!(
                    "{} does not match the {name}:\n{error}",
                    golden.display()
                ));
            }
        }
    }
    if checked == 0 {
        return Err(format!(
            "no SARIF goldens found under {}",
            fixtures.display()
        ));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn terse_multibyte_legend_round_trips_and_validates_check_schema() -> Result<(), String> {
    let workspace = build_workspace(
        &[FileSpec {
            fns: vec![FnSpec {
                threshold: 2,
                then_value: 1,
                else_value: 51,
                pinned: false,
            }],
        }],
        0,
    );
    let mut rendered = analyze(&workspace, &[0])?;
    let finding = rendered
        .output
        .findings
        .first_mut()
        .ok_or("no finding produced")?;
    let unicode = "雪".repeat(8); // 24 UTF-8 bytes, eight Unicode characters.
    let below = format!("{}ab", "雪".repeat(7)); // 23 UTF-8 bytes.
    let escaped = "quoted \" and backslash \\ repeated".to_string();
    assert_eq!(unicode.len(), 24);
    assert_eq!(below.len(), 23);
    finding.evidence = [unicode.clone(), below.clone(), escaped.clone()]
        .into_iter()
        .flat_map(|text| std::iter::repeat_n(text, 4))
        .collect();
    let full_text = render_check(&rendered.output, &OutputFormat::Json)?;
    let terse = render_check(&rendered.output, &OutputFormat::JsonTerse)?;
    let full: Value = serde_json::from_str(&full_text).map_err(|error| error.to_string())?;
    let terse_value: Value = serde_json::from_str(&terse).map_err(|error| error.to_string())?;
    let observed_table = terse_value
        .get("observed_value_table")
        .and_then(Value::as_array);
    let restore_observed_rows = |rows: &Value| -> Result<Value, String> {
        let Some(items) = rows.as_array() else {
            return Ok(rows.clone());
        };
        let mut restored = Vec::with_capacity(items.len());
        for row in items {
            if row.is_object() {
                restored.push(row.clone());
                continue;
            }
            let index = row
                .as_u64()
                .ok_or_else(|| format!("observed row is not an object or table index: {row}"))?;
            let replacement = observed_table
                .and_then(|table| {
                    usize::try_from(index)
                        .ok()
                        .and_then(|index| table.get(index))
                })
                .ok_or_else(|| format!("observed row index has no table entry: {row}"))?;
            restored.push(replacement.clone());
        }
        Ok(Value::Array(restored))
    };
    let legend = terse_value["evidence_legend"]
        .as_object()
        .ok_or("expected a legend")?;
    assert!(
        legend
            .values()
            .any(|value| value.as_str() == Some(unicode.as_str()))
    );
    assert!(
        legend
            .values()
            .any(|value| value.as_str() == Some(escaped.as_str()))
    );
    assert!(
        !legend
            .values()
            .any(|value| value.as_str() == Some(below.as_str()))
    );
    let entries = terse_value["findings"][0]["evidence"]
        .as_array()
        .ok_or("missing terse evidence")?;
    let expanded: Vec<Value> = entries
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .and_then(|text| legend.get(text))
                .cloned()
                .unwrap_or_else(|| entry.clone())
        })
        .collect();
    assert_eq!(Some(&expanded), full["findings"][0]["evidence"].as_array());
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.as_str() == Some(below.as_str()))
            .count(),
        4
    );

    let schema_bytes = std::fs::read(repo_path("schemas/ripr/check.schema.json"))
        .map_err(|error| error.to_string())?;
    let schema = exact_schema_json::parse(&schema_bytes)?;
    validate(&full_text, &schema)?;
    validate(&terse, &schema)?;
    // Check the actual committed value schema directly as well as through the
    // full document, including invalid types and the empty-template boundary.
    let legend_schema = schema
        .pointer("/properties/evidence_legend/additionalProperties")
        .ok_or("missing legend value schema")?;
    for template in legend.values() {
        let text = serde_json::to_string(template).map_err(|error| error.to_string())?;
        validate(&text, legend_schema)?;
    }
    for invalid in ["\"\"", "24", "null"] {
        assert!(
            validate(invalid, legend_schema).is_err(),
            "invalid legend template {invalid}"
        );
    }
    let aliases = terse_value["dropped_aliases"]
        .as_array()
        .ok_or("expected dropped_aliases")?;
    assert_eq!(aliases.first(), Some(&Value::from("suggested_next_action")));
    assert!(
        terse_value["findings"][0]
            .get("suggested_next_action")
            .is_none()
    );
    // #13673: per finding, terse drops an activation alias exactly when the
    // full copy is non-empty and equal to activation's; otherwise it is kept
    // verbatim. Full JSON always carries both arrays (the schema lists them
    // as optional for terse, so this test holds the full-json guarantee).
    let full_findings = full["findings"].as_array().ok_or("full findings")?;
    let terse_findings = terse_value["findings"].as_array().ok_or("terse findings")?;
    assert_eq!(full_findings.len(), terse_findings.len());
    for alias in ["observed_values", "missing_discriminators"] {
        let mut any_dropped = false;
        for (full_finding, terse_finding) in full_findings.iter().zip(terse_findings) {
            let value = full_finding
                .get(alias)
                .ok_or(format!("full json lacks {alias}"))?;
            let droppable = value.as_array().is_some_and(|items| !items.is_empty())
                && full_finding["activation"].get(alias) == Some(value);
            if droppable {
                any_dropped = true;
                assert!(terse_finding.get(alias).is_none(), "{alias} kept");
                let owner = if alias == "observed_values" {
                    restore_observed_rows(&terse_finding["activation"][alias])?
                } else {
                    terse_finding["activation"][alias].clone()
                };
                assert_eq!(&owner, value, "{alias}");
            } else {
                let actual = match terse_finding.get(alias) {
                    Some(rows) if alias == "observed_values" => Some(restore_observed_rows(rows)?),
                    Some(rows) => Some(rows.clone()),
                    None => None,
                };
                assert_eq!(actual.as_ref(), Some(value), "{alias} dropped");
            }
        }
        assert_eq!(
            aliases.contains(&Value::from(alias)),
            any_dropped,
            "dropped_aliases lists {alias} exactly when a finding dropped it"
        );
    }
    // #13673: `canonical_gap_id` and basis-free `evidence_stages` rows drop
    // exactly when they restate their owner, and the dropped value is
    // recoverable from that owner.
    let stage_order = ["reach", "infect", "propagate", "observe", "discriminate"];
    let (mut gap_dropped, mut stages_dropped) = (false, false);
    for (full_finding, terse_finding) in full_findings.iter().zip(terse_findings) {
        if let Some(id) = full_finding.get("canonical_gap_id") {
            let restated = full_finding["canonical_gap"].get("id") == Some(id);
            assert_eq!(terse_finding.get("canonical_gap_id").is_none(), restated);
            gap_dropped |= restated;
        }
        if let Some(rows) = full_finding.get("evidence_stages") {
            // #13453: terse carries no `tests` on a stage row.
            let mut rows = rows.clone();
            for row in rows.as_array_mut().into_iter().flatten() {
                if let Some(row) = row.as_object_mut() {
                    row.remove("tests");
                }
            }
            let rebuilt: Vec<Value> = stage_order
                .iter()
                .map(|stage| {
                    serde_json::json!({
                        "stage": stage,
                        "state": full_finding["ripr"][stage]["state"],
                        "confidence": full_finding["ripr"][stage]["confidence"],
                    })
                })
                .collect();
            let restated = rows.as_array() == Some(&rebuilt);
            assert_eq!(terse_finding.get("evidence_stages").is_none(), restated);
            if !restated {
                assert_eq!(terse_finding["evidence_stages"], rows);
            }
            stages_dropped |= restated;
        }
    }
    assert_eq!(
        aliases.contains(&Value::from("canonical_gap_id")),
        gap_dropped
    );
    assert_eq!(
        aliases.contains(&Value::from("evidence_stages")),
        stages_dropped
    );
    assert!(
        gap_dropped && stages_dropped,
        "fixture must exercise both aliases"
    );
    // The schema's terse branch cannot tie a missing action to its alias
    // without a version bump, so the producer invariant is held here.
    for terse_finding in terse_findings {
        if terse_finding.get("suggested_next_action").is_none() {
            assert!(aliases.contains(&Value::from("suggested_next_action")));
        }
    }
    assert!(
        full_findings
            .iter()
            .any(|finding| finding["observed_values"]
                .as_array()
                .is_some_and(|items| !items.is_empty())),
        "fixture must exercise a non-empty activation alias"
    );
    assert_eq!(
        terse_value["findings"][0]["recommended_next_step"],
        full["findings"][0]["suggested_next_action"]
    );
    // The profile and alias declaration jointly authorize the one omission.
    for missing in ["rendering", "dropped_aliases"] {
        let mut invalid = terse_value.clone();
        invalid
            .as_object_mut()
            .ok_or("terse is not an object")?
            .remove(missing);
        let invalid = serde_json::to_string(&invalid).map_err(|error| error.to_string())?;
        assert!(validate(&invalid, &schema).is_err(), "missing {missing}");
    }
    for key in ["recommended_next_step", "id", "classification"] {
        let mut invalid = terse_value.clone();
        invalid["findings"][0]
            .as_object_mut()
            .ok_or("missing finding")?
            .remove(key);
        let invalid = serde_json::to_string(&invalid).map_err(|error| error.to_string())?;
        assert!(validate(&invalid, &schema).is_err(), "missing {key}");
    }
    let mut invalid = full.clone();
    invalid["findings"][0]
        .as_object_mut()
        .ok_or("missing finding")?
        .remove("suggested_next_action");
    let invalid = serde_json::to_string(&invalid).map_err(|error| error.to_string())?;
    assert!(
        validate(&invalid, &schema).is_err(),
        "full JSON requires its action"
    );
    // Restore the former character-count bound as a wrong-schema control.
    let mut old: Value =
        serde_json::from_slice(&schema_bytes).map_err(|error| error.to_string())?;
    old["properties"]["evidence_legend"]["additionalProperties"]["minLength"] = Value::from(24);
    let old_text = serde_json::to_string(&old).map_err(|error| error.to_string())?;
    let old_schema = exact_schema_json::parse(old_text.as_bytes())?;
    assert!(
        validate(&terse, &old_schema).is_err(),
        "old schema must reject the real terse document"
    );
    let old_legend_schema = old_schema
        .pointer("/properties/evidence_legend/additionalProperties")
        .ok_or("missing old legend value schema")?;
    let template = serde_json::to_string(&unicode).map_err(|error| error.to_string())?;
    assert!(
        validate(&template, old_legend_schema).is_err(),
        "former character bound must reject the real multibyte template"
    );
    Ok(())
}

/// A scratch copy of a fixture's `input/` tree without its `target/`
/// cache, so a run never writes into the committed fixture.
fn copy_fixture_input(fixture: &Path) -> Result<Scratch, String> {
    fn copy(from: &Path, to: &Path) -> Result<(), String> {
        std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
        let entries =
            std::fs::read_dir(from).map_err(|error| format!("read {}: {error}", from.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let target = to.join(entry.file_name());
            if path.is_dir() {
                if entry.file_name() != "target" {
                    copy(&path, &target)?;
                }
            } else {
                std::fs::copy(&path, &target)
                    .map_err(|error| format!("copy {}: {error}", path.display()))?;
            }
        }
        Ok(())
    }
    let scratch = Scratch::create()?;
    copy(&fixture.join("input"), &scratch.0)?;
    Ok(scratch)
}

/// Runs the built `ripr` binary with `args` in `cwd` and returns stdout,
/// failing on a spawn error or an empty document.
fn ripr_sarif_stdout(cwd: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String, String> {
    let binary = crate::test_binary::packed_ripr_binary()?
        .map_or_else(crate::reports::ripr_fixture_binary, Ok)?;
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let output =
        crate::run::capture_output_in_dir_with_envs(&binary, &args, cwd, "ripr check", envs, &[])?;
    if output.stdout.trim().is_empty() {
        return Err(format!(
            "ripr {} wrote no document (status {}):\n{}",
            args.join(" "),
            output.status,
            output.stderr
        ));
    }
    Ok(output.stdout)
}

/// #17458 row 4: the SARIF documents the generated workspaces never reach
/// (a refusal and a results array cut by `RIPR_SARIF_RESULTS_BYTES`) are
/// produced by the real binary and validated against the OASIS 2.1.0 schema
/// and the code-scanning envelope, after a control confirms each document is
/// the intended subject. The seam-evidence-failed notification stays covered
/// by the producer's field tests only: no CLI input forces that pass to fail.
#[test]
fn refusal_and_byte_bounded_sarif_validate_against_oasis_schema() -> Result<(), String> {
    let oasis = oasis_sarif_schema()?;
    let envelope = exact_schema_json::parse(SARIF_ENVELOPE_SCHEMA.as_bytes())?;
    // A diff with two findings (the one-byte budget keeps the first) and a
    // repository with three seams.
    let diff_fixture = repo_path("fixtures/typescript_rejects_literal_equality");
    let repo_fixture = repo_path("fixtures/all_no_path_disclosure");
    let diff_root = copy_fixture_input(&diff_fixture)?;
    let repo_root = copy_fixture_input(&repo_fixture)?;
    let diff = diff_fixture
        .join("diff.patch")
        .to_string_lossy()
        .into_owned();
    let diff_root_text = diff_root.0.to_string_lossy().into_owned();
    let repo_root_text = repo_root.0.to_string_lossy().into_owned();
    let missing = repo_root
        .0
        .join("missing-root")
        .to_string_lossy()
        .into_owned();
    let mut documents: Vec<(String, String, &str)> = Vec::new();
    for format in ["sarif", "sarif-compact", "repo-sarif", "repo-sarif-compact"] {
        let text = ripr_sarif_stdout(
            &repo_root.0,
            &["check", "--root", &missing, "--format", format],
            &[],
        )?;
        documents.push((format!("{format} refusal"), text, "refused"));
    }
    for (format, root, scope_args) in [
        (
            "sarif",
            &diff_root_text,
            vec!["--diff", diff.as_str(), "--mode", "draft"],
        ),
        (
            "sarif-compact",
            &diff_root_text,
            vec!["--diff", diff.as_str(), "--mode", "draft"],
        ),
        ("repo-sarif", &repo_root_text, Vec::new()),
        ("repo-sarif-compact", &repo_root_text, Vec::new()),
    ] {
        let mut args = vec!["check", "--root", root.as_str(), "--format", format];
        args.extend(scope_args);
        let text = ripr_sarif_stdout(
            Path::new(root.as_str()),
            &args,
            &[("RIPR_SARIF_RESULTS_BYTES", "1")],
        )?;
        documents.push((format!("{format} bounded"), text, "bounded"));
    }
    let mut failures = Vec::new();
    for (label, text, kind) in &documents {
        // Control: the document is the intended subject, not a clean run.
        let parsed: Value = serde_json::from_str(text)
            .map_err(|error| format!("{label} is not JSON: {error}\n{text}"))?;
        let properties = &parsed["runs"][0]["properties"];
        let subject = match *kind {
            "refused" => properties["run_status"] == "refused",
            _ => properties["document_complete"] == false,
        };
        if !subject {
            failures.push(format!("{label} is not a {kind} document: {properties}"));
            continue;
        }
        for (name, schema) in [
            ("OASIS 2.1.0 schema", &oasis),
            ("2.1.0 envelope", &envelope),
        ] {
            if let Err(error) = validate(text, schema) {
                failures.push(format!("{label} does not match the {name}:\n{error}"));
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, max_shrink_iters: 24, .. ProptestConfig::default() })]

    /// Properties 1 and 3 over generated analysis results.
    #[test]
    fn renderers_use_only_static_vocabulary_and_validate_against_schemas(
        specs in workspace_spec(),
    ) {
        let workspace = build_workspace(&specs, 0);
        let order: Vec<usize> = (0..workspace.sections.len()).collect();
        let rendered = analyze(&workspace, &order).map_err(TestCaseError::fail)?;
        prop_assert!(!rendered.output.findings.is_empty(), "generator produced no findings");
        check_vocabulary(&rendered, &crate::forbidden_static_terms())
            .map_err(TestCaseError::fail)?;
        check_schemas(&rendered).map_err(TestCaseError::fail)?;
    }

    /// Property 2: ids are unique and stable under reordering the diff's
    /// file sections and under unrelated line shifts.
    #[test]
    fn finding_ids_are_unique_and_stable(
        specs in workspace_spec(),
        lead in 1usize..5,
    ) {
        let workspace = build_workspace(&specs, 0);
        let forward: Vec<usize> = (0..workspace.sections.len()).collect();
        let reversed: Vec<usize> = forward.iter().rev().copied().collect();
        let base = check_unique_ids(&analyze(&workspace, &forward).map_err(TestCaseError::fail)?)
            .map_err(TestCaseError::fail)?;
        prop_assert!(!base.is_empty(), "generator produced no findings");
        let reordered = check_unique_ids(&analyze(&workspace, &reversed).map_err(TestCaseError::fail)?)
            .map_err(TestCaseError::fail)?;
        prop_assert_eq!(&base, &reordered, "diff section order changed the finding id to payload mapping");
        let shifted_workspace = build_workspace(&specs, lead);
        let shifted = check_unique_ids(&analyze(&shifted_workspace, &forward).map_err(TestCaseError::fail)?)
            .map_err(TestCaseError::fail)?;
        prop_assert_eq!(&base, &shifted, "unrelated line shift changed the finding id to payload mapping");
    }
}

/// Negative experiments: the checks must fail on injected faults, otherwise
/// the properties above could pass vacuously.
mod negative {
    use super::*;

    fn one_fn_sample() -> Result<Rendered, String> {
        let specs = vec![FileSpec {
            fns: vec![FnSpec {
                threshold: 5,
                then_value: 7,
                else_value: 60,
                pinned: false,
            }],
        }];
        analyze(&build_workspace(&specs, 0), &[0])
    }

    #[test]
    fn injected_forbidden_word_fails_the_vocabulary_check() -> Result<(), String> {
        let mut rendered = one_fn_sample()?;
        let forbidden = crate::forbidden_static_terms();
        check_vocabulary(&rendered, &forbidden)?;
        let word = forbidden.first().ok_or("no forbidden terms")?.clone();
        for index in 0..rendered.by_format.len() {
            let original = rendered.by_format[index].1.clone();
            rendered.by_format[index].1 = format!("{original}\nmutant {word}\n");
            if check_vocabulary(&rendered, &forbidden).is_ok() {
                return Err(format!(
                    "{} render accepted forbidden word `{word}`",
                    rendered.by_format[index].0
                ));
            }
            rendered.by_format[index].1 = original;
        }
        Ok(())
    }

    #[test]
    fn injected_foreign_class_fails_the_vocabulary_check() -> Result<(), String> {
        let mut rendered = one_fn_sample()?;
        let mut changed = false;
        for (name, text) in &mut rendered.by_format {
            if *name == "json" {
                let edited = text.replace("\"classification\": \"", "\"classification\": \"sound_");
                changed = edited != *text;
                *text = edited;
            }
        }
        if !changed {
            return Err("fixture did not carry a classification to corrupt".to_string());
        }
        if check_vocabulary(&rendered, &crate::forbidden_static_terms()).is_ok() {
            return Err("foreign class token was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn injected_foreign_sarif_rule_fails_the_vocabulary_check() -> Result<(), String> {
        let mut rendered = one_fn_sample()?;
        let mut changed = false;
        for (name, text) in &mut rendered.by_format {
            if *name == "sarif" {
                let edited = text.replace("ripr.finding.", "ripr.finding.sound_");
                changed = edited != *text;
                *text = edited;
            }
        }
        if !changed {
            return Err("fixture did not carry a SARIF rule to corrupt".to_string());
        }
        if check_vocabulary(&rendered, &crate::forbidden_static_terms()).is_ok() {
            return Err("foreign SARIF rule class was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn injected_duplicate_id_fails_the_uniqueness_check() -> Result<(), String> {
        let specs = vec![FileSpec {
            fns: vec![
                FnSpec {
                    threshold: 5,
                    then_value: 7,
                    else_value: 60,
                    pinned: false,
                },
                FnSpec {
                    threshold: 9,
                    then_value: 8,
                    else_value: 70,
                    pinned: true,
                },
            ],
        }];
        let mut rendered = analyze(&build_workspace(&specs, 0), &[0])?;
        check_unique_ids(&rendered)?;
        if rendered.output.findings.len() < 2 {
            return Err("sample did not produce two findings".to_string());
        }
        let first = rendered.output.findings[0].id.clone();
        rendered.output.findings[1].id = first;
        if check_unique_ids(&rendered).is_ok() {
            return Err("duplicate id was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn schema_check_rejects_drifted_json_and_sarif() -> Result<(), String> {
        let mut rendered = one_fn_sample()?;
        check_schemas(&rendered)?;
        let mut json_changed = false;
        for (name, text) in &mut rendered.by_format {
            if *name == "json" {
                let edited = text.replace("\"tool\": \"ripr\"", "\"tool\": \"other\"");
                json_changed = edited != *text;
                *text = edited;
            }
        }
        if !json_changed {
            return Err("JSON mutation did not change the rendered text".to_string());
        }
        if check_schemas(&rendered).is_ok() {
            return Err("drifted JSON was accepted".to_string());
        }
        let mut rendered = one_fn_sample()?;
        let mut sarif_changed = false;
        for (name, text) in &mut rendered.by_format {
            if *name == "sarif" {
                let edited = text.replace("\"2.1.0\"", "\"2.0.0\"");
                sarif_changed = edited != *text;
                *text = edited;
            }
        }
        if !sarif_changed {
            return Err("SARIF mutation did not change the rendered text".to_string());
        }
        if check_schemas(&rendered).is_ok() {
            return Err("drifted SARIF was accepted".to_string());
        }
        Ok(())
    }

    /// The published schema admits these renames and retypes inside its open
    /// finding sub-objects; the shape pins must reject each one (#17426).
    #[test]
    fn finding_shape_pins_reject_drift_the_published_schema_admits() -> Result<(), String> {
        let rendered = one_fn_sample()?;
        let json: Value = serde_json::from_str(rendered_text(&rendered, "json")?)
            .map_err(|error| error.to_string())?;
        let path = repo_path("schemas/ripr/check.schema.json");
        let bytes =
            std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
        let published = exact_schema_json::parse(&bytes)?;
        let pins = finding_shape_pins(false)?;
        let rename =
            |value: &mut Value, pointer: &str, from: &str, to: &str| -> Result<(), String> {
                let object = value
                    .pointer_mut(pointer)
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| format!("sample has no object at {pointer}"))?;
                let moved = object
                    .remove(from)
                    .ok_or_else(|| format!("sample has no `{from}` at {pointer}"))?;
                object.insert(to.to_string(), moved);
                Ok(())
            };
        let set = |value: &mut Value, pointer: &str, replacement: Value| -> Result<(), String> {
            *value
                .pointer_mut(pointer)
                .ok_or_else(|| format!("sample has no value at {pointer}"))? = replacement;
            Ok(())
        };
        type Mutation = Box<dyn Fn(&mut Value) -> Result<(), String>>;
        let mutations: Vec<(&str, Mutation)> = vec![
            (
                "related test oracle_strength renamed",
                Box::new(move |v: &mut Value| {
                    rename(
                        v,
                        "/findings/0/related_tests/0",
                        "oracle_strength",
                        "oracleStrength",
                    )
                }),
            ),
            (
                "related test file renamed",
                Box::new(move |v: &mut Value| {
                    rename(v, "/findings/0/related_tests/0", "file", "path")
                }),
            ),
            (
                "related test line retyped",
                Box::new(move |v: &mut Value| {
                    set(v, "/findings/0/related_tests/0/line", Value::from("7"))
                }),
            ),
            (
                "canonical gap id renamed",
                Box::new(move |v: &mut Value| {
                    rename(v, "/findings/0/canonical_gap", "id", "gap_id")
                }),
            ),
            (
                "flow sink line zero",
                Box::new(move |v: &mut Value| {
                    set(v, "/findings/0/flow_sinks/0/line", Value::from(0))
                }),
            ),
            (
                "assertion text retyped",
                Box::new(move |v: &mut Value| {
                    let texts = v
                        .pointer_mut("/findings/0/assertion_texts")
                        .and_then(Value::as_object_mut)
                        .ok_or("sample has no assertion_texts")?;
                    texts.insert("1".to_string(), Value::from(1));
                    Ok(())
                }),
            ),
        ];
        for (name, mutate) in mutations {
            let mut drifted = json.clone();
            mutate(&mut drifted)?;
            let text = serde_json::to_string(&drifted).map_err(|error| error.to_string())?;
            validate(&text, &published).map_err(|error| {
                format!("{name}: the published schema already rejects it, so this control is stale: {error}")
            })?;
            if validate(&text, &pins).is_ok() {
                return Err(format!("{name}: the finding shape pins accepted the drift"));
            }
        }
        Ok(())
    }

    /// `check_schemas` itself must apply the pins to both JSON renders, so a
    /// drifted related-test row in either fails the property run.
    #[test]
    fn schema_check_applies_the_finding_shape_pins_to_json_and_terse() -> Result<(), String> {
        for format in ["json", "json_terse"] {
            let mut rendered = one_fn_sample()?;
            check_schemas(&rendered)?;
            let entry = rendered
                .by_format
                .iter_mut()
                .find(|(name, _)| *name == format)
                .ok_or_else(|| format!("no {format} render"))?;
            let mut value: Value =
                serde_json::from_str(&entry.1).map_err(|error| error.to_string())?;
            let row = value
                .pointer_mut("/findings/0/related_tests/0")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| format!("{format} sample has no related-test row"))?;
            // A full row renames `oracle_strength`; a terse `table_row`
            // reference is retyped, since its core fields live in the table.
            if let Some(strength) = row.remove("oracle_strength") {
                row.insert("oracleStrength".to_string(), strength);
            } else if row.contains_key("table_row") {
                row.insert("table_row".to_string(), Value::from("0"));
            } else {
                return Err(format!("{format} row has neither form: {row:?}"));
            }
            entry.1 = serde_json::to_string(&value).map_err(|error| error.to_string())?;
            match check_schemas(&rendered) {
                Ok(()) => return Err(format!("{format}: drifted row was accepted")),
                Err(error) if error.contains("pinned finding sub-object shapes") => {}
                Err(error) => {
                    return Err(format!("{format}: rejected for another reason: {error}"));
                }
            }
        }
        Ok(())
    }

    /// The envelope subset admits unknown result fields; the OASIS schema
    /// closes `result`, so only the OASIS check catches this drift.
    #[test]
    fn oasis_schema_rejects_an_unknown_sarif_result_field_the_envelope_admits() -> Result<(), String>
    {
        let rendered = one_fn_sample()?;
        let sarif = rendered_text(&rendered, "sarif")?;
        let drifted = sarif.replacen(
            "\"ruleId\":",
            "\"ripr_rule\": \"x\",\n          \"ruleId\":",
            1,
        );
        if drifted == sarif {
            return Err("SARIF mutation did not change the rendered text".to_string());
        }
        let envelope = exact_schema_json::parse(SARIF_ENVELOPE_SCHEMA.as_bytes())?;
        validate(&drifted, &envelope)
            .map_err(|error| format!("envelope unexpectedly rejected the drift: {error}"))?;
        match validate(&drifted, &oasis_sarif_schema()?) {
            Ok(()) => Err("OASIS schema accepted an unknown result field".to_string()),
            Err(error) if error.contains("ripr_rule") => Ok(()),
            Err(error) => Err(format!(
                "OASIS schema rejected the drift for another reason: {error}"
            )),
        }
    }

    /// The generator must reach more than one class, or the vocabulary
    /// property would only ever see a single token.
    #[test]
    fn generator_reaches_more_than_one_class() -> Result<(), String> {
        let specs = vec![FileSpec {
            fns: vec![
                FnSpec {
                    threshold: 5,
                    then_value: 7,
                    else_value: 60,
                    pinned: false,
                },
                FnSpec {
                    threshold: 9,
                    then_value: 8,
                    else_value: 70,
                    pinned: true,
                },
            ],
        }];
        let rendered = analyze(&build_workspace(&specs, 0), &[0])?;
        let classes: BTreeSet<&str> = rendered
            .output
            .findings
            .iter()
            .map(|finding| finding.class.as_str())
            .collect();
        if classes.len() < 2 {
            return Err(format!("only reached {classes:?}"));
        }
        Ok(())
    }
}
