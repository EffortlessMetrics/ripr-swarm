//! Semantic compaction for the `json-terse` rendering mode.
//!
//! `json-compact` (#13103) only removes insignificant whitespace: its parsed
//! document is byte-value identical to `json`. `json-terse` goes one layer
//! further for LLM/agent consumers that pay per token on findings:
//!
//! 1. Repeated prose templates in `evidence_path`, `evidence`, `missing`,
//!    `assertion_texts`, the `ripr.<stage>.summary` strings,
//!    `related_tests[].oracle` / `related_tests[].why` strings,
//!    `flow_sinks[].text` strings and repeated repair-card guidance (#13673)
//!    are replaced by stable short codes (`E0001`, ...), and
//!    the full templates are emitted once in an `evidence_legend` block at the
//!    document head. Expanding the codes through the legend reconstructs the
//!    exact original strings, in order.
//! 2. Known aliases are omitted when they equal their owner:
//!    `suggested_next_action` (owner `recommended_next_step`), and the
//!    finding-level `observed_values` / `missing_discriminators` (owner: the
//!    same-named arrays inside `activation`, #13673), `canonical_gap_id` (owner
//!    `canonical_gap.id`) and basis-free `evidence_stages` (owner: the `ripr`
//!    stage objects, in reach..discriminate order). The document records each
//!    dropped alias once in `dropped_aliases`. Other fields remain verbatim even
//!    when values match.
//!    `evidence_stages[].tests` is left out (#13453): it adds one list per
//!    stage and finding, and `json` and `json-compact` carry it.
//!
//! 3. A related-test row core (`name`, `file`, `line`, `oracle`,
//!    `oracle_kind`, `oracle_strength`) that repeats across rows is emitted
//!    once in a document-level `related_test_table` (#13673). Each row that
//!    used it keeps `table_row` (the table index) and its per-finding fields.
//! 4. An observed-value or flow-sink object row that repeats within or across
//!    findings is emitted once in the document-level `observed_value_table` or
//!    `flow_sink_table` (#13673). Each use becomes the row's zero-based table
//!    index; restoring replaces the index by that object.
//!
//! What terse does *not* do: it never drops a finding, never changes a
//! verdict/classification/severity/confidence or `ripr` stage state and
//! confidence, and never touches nested values outside the coded or indexed
//! surfaces. See `docs/OUTPUT_SCHEMA.md` "json-terse" for the consumer-facing
//! contract.

use serde_json::Value;
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::HashMap;

/// Prose below this UTF-8 byte threshold stays verbatim even when repeated.
const MIN_LEGEND_TEXT_LEN: usize = 24;

/// Finding-array fields whose repeated sentence templates are coded.
const PROSE_ARRAYS: [&str; 3] = ["evidence_path", "evidence", "missing"];

/// Map field whose values (assertion source lines) are coded the same way.
const ASSERTION_TEXTS: &str = "assertion_texts";

/// Key of the prose summary inside each `ripr` stage object, coded like the
/// prose arrays (#13673).
const RIPR_SUMMARY_KEY: &str = "summary";

/// Related-test rows whose prose fields are coded (#13673): the oracle line
/// repeats the finding's `assertion_texts` value and the same test row in
/// every other finding, and the `why` sentence repeats across rows.
const RELATED_TESTS: &str = "related_tests";
const RELATED_TEST_PROSE: [&str; 2] = ["oracle", "why"];

/// Related-test row fields that describe the test itself, not its relation to
/// the finding (#13673). A core repeated across rows is emitted once in the
/// document-level [`RELATED_TEST_TABLE_KEY`] array, and each row that used it
/// keeps only [`TABLE_ROW_KEY`] plus its per-finding fields.
const RELATED_TEST_CORE: [&str; 6] = [
    "name",
    "file",
    "line",
    "oracle",
    "oracle_kind",
    "oracle_strength",
];
const RELATED_TEST_TABLE_KEY: &str = "related_test_table";
const TABLE_ROW_KEY: &str = "table_row";

/// Indexed object-row surfaces (#13673). A repeated row moves to the named
/// document-level table; each use becomes its zero-based integer index.
const ACTIVATION: &str = "activation";
const OBSERVED_VALUES: &str = "observed_values";
const OBSERVED_VALUE_TABLE_KEY: &str = "observed_value_table";
const FLOW_SINKS: &str = "flow_sinks";
const FLOW_SINK_TABLE_KEY: &str = "flow_sink_table";
const FLOW_SINK_TEXT: &str = "text";

/// Repair-card surfaces whose repeated explanatory strings are coded (#13673).
/// Identifiers, commands, file names, enum-like states, verification commands,
/// discriminator expressions and assertion drafts stay verbatim: an agent
/// reads those as routes or machine-actionable test inputs, not prose.
const REPAIR_CARDS: [&str; 2] = ["python_repair_card", "typescript_repair_packet"];
const REPAIR_CARD_TEXT_FIELDS: [&str; 3] = [
    "changed_behavior",
    "current_test_evidence",
    "recommended_test_shape",
];
const REPAIR_CARD_TEXT_ARRAYS: [&str; 3] = ["stop_conditions", "limits", "must_not_change"];

/// Marker stamped at the document head so consumers can key on the rendering
/// profile without sniffing for the legend.
const RENDERING_MODE_KEY: &str = "rendering";
const RENDERING_MODE_VALUE: &str = "terse";
const LEGEND_KEY: &str = "evidence_legend";
const DROPPED_ALIASES_KEY: &str = "dropped_aliases";
/// Every alias terse may omit, in `dropped_aliases` emission order.
const KNOWN_ALIASES: [&str; 5] = [
    "suggested_next_action",
    "observed_values",
    "missing_discriminators",
    "canonical_gap_id",
    "evidence_stages",
];
/// Indices into [`KNOWN_ALIASES`]; the const block below pins them to the names.
const GAP_ID_ALIAS: usize = 3;
const STAGES_ALIAS: usize = 4;
const _: () = {
    assert!(matches!(
        KNOWN_ALIASES[GAP_ID_ALIAS].as_bytes(),
        b"canonical_gap_id"
    ));
    assert!(matches!(
        KNOWN_ALIASES[STAGES_ALIAS].as_bytes(),
        b"evidence_stages"
    ));
};
/// The `ripr` stage keys in the order `evidence_stages` rows are emitted.
const STAGE_ORDER: [&str; 5] = ["reach", "infect", "propagate", "observe", "discriminate"];
/// Key of the test attribution an `evidence_stages` row may carry (#13453).
const STAGE_TESTS_KEY: &str = "tests";
// Entry costs include a comma each. The outer comma replaces the final one,
// leaving the field's key quotes, colon and braces as shared overhead.
const LEGEND_FIELD_OVERHEAD: usize = LEGEND_KEY.len() + 5;

/// Compacts an already-rendered, stamped check JSON document (`json-terse`).
///
/// The input is this crate's own producer output, so a parse failure is a
/// production bug, not a recoverable transport state: fail closed with an
/// error rather than silently passing a full document through as "terse".
pub(crate) fn render_terse(rendered: &str) -> Result<String, String> {
    let mut document: Value = serde_json::from_str(rendered)
        .map_err(|err| format!("failed to render terse JSON: {err}"))?;
    let Value::Object(ref mut root) = document else {
        return Err("failed to render terse JSON: check document is not an object".to_string());
    };

    let mut table = hoist_related_test_cores(root);
    let observed_value_table = hoist_indexed_object_rows(root, IndexedRowKind::ObservedValue)?;
    let mut flow_sink_table = hoist_indexed_object_rows(root, IndexedRowKind::FlowSink)?;
    let mut coder = LegendCoder::default();
    if let Some(Value::Array(findings)) = root.get("findings") {
        for finding in findings.iter().filter_map(Value::as_object) {
            // The full renderer writes `ripr` before the prose arrays, so its
            // stage summaries are observed first to keep first-appearance order.
            for text in ripr_stage_summaries(finding) {
                coder.observe(text);
            }
            for key in PROSE_ARRAYS {
                if let Some(Value::Array(entries)) = finding.get(key) {
                    for text in entries.iter().filter_map(Value::as_str) {
                        coder.observe(text);
                    }
                }
            }
            if let Some(Value::Object(assertions)) = finding.get(ASSERTION_TEXTS) {
                for text in assertions.values().filter_map(Value::as_str) {
                    coder.observe(text);
                }
            }
            for text in related_test_prose(finding) {
                coder.observe(text);
            }
            if let Some(Value::Array(rows)) = finding.get(FLOW_SINKS) {
                for text in rows
                    .iter()
                    .filter_map(Value::as_object)
                    .filter_map(|row| row.get(FLOW_SINK_TEXT))
                    .filter_map(Value::as_str)
                {
                    coder.observe(text);
                }
            }
            for key in REPAIR_CARDS {
                if let Some(card) = finding.get(key) {
                    observe_repair_card_texts(card, &mut coder);
                }
            }
        }
    }
    // A table core carries no `why`; its `oracle` is still a coded surface,
    // so a literal code-shaped oracle reserves that code. Indexed rows are
    // single authoritative copies in their tables, while unique rows still
    // inline count toward the repeated-prose threshold.
    for core in table.iter().filter_map(Value::as_object) {
        if let Some(text) = core.get("oracle").and_then(Value::as_str) {
            coder.observe(text);
        }
    }
    for row in flow_sink_table.iter().filter_map(Value::as_object) {
        if let Some(text) = row.get(FLOW_SINK_TEXT).and_then(Value::as_str) {
            coder.observe(text);
        }
    }
    coder.select_legend()?;
    if let Some(Value::Array(findings)) = root.get_mut("findings") {
        for finding in findings.iter_mut().filter_map(Value::as_object_mut) {
            compact_finding(finding, &mut coder);
        }
    }
    for core in table.iter_mut().filter_map(Value::as_object_mut) {
        code_related_test_prose(core, &coder);
    }
    for row in flow_sink_table.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(text) = row
            .get_mut(FLOW_SINK_TEXT)
            .filter(|value| value.is_string())
        {
            coder.code_exact_value(text);
        }
    }
    if !table.is_empty() {
        root.insert(RELATED_TEST_TABLE_KEY.to_string(), Value::Array(table));
    }
    if !observed_value_table.is_empty() {
        root.insert(
            OBSERVED_VALUE_TABLE_KEY.to_string(),
            Value::Array(observed_value_table),
        );
    }
    if !flow_sink_table.is_empty() {
        root.insert(
            FLOW_SINK_TABLE_KEY.to_string(),
            Value::Array(flow_sink_table),
        );
    }

    if !coder.legend.is_empty() {
        let mut legend = serde_json::Map::new();
        for (code, text) in &coder.legend {
            legend.insert(code.clone(), Value::String(text.clone()));
        }
        root.insert(LEGEND_KEY.to_string(), Value::Object(legend));
    }
    let mut dropped = Vec::new();
    for (alias, was_dropped) in KNOWN_ALIASES.iter().zip(coder.dropped_aliases) {
        if was_dropped {
            dropped.push(Value::String((*alias).to_string()));
        }
    }
    if !dropped.is_empty() {
        root.insert(DROPPED_ALIASES_KEY.to_string(), Value::Array(dropped));
    }
    root.insert(
        RENDERING_MODE_KEY.to_string(),
        Value::String(RENDERING_MODE_VALUE.to_string()),
    );

    let mut minified = serde_json::to_string(&document)
        .map_err(|err| format!("failed to render terse JSON: {err}"))?;
    minified.push('\n');
    Ok(minified)
}

#[derive(Clone, Copy)]
enum IndexedRowKind {
    ObservedValue,
    FlowSink,
}

impl IndexedRowKind {
    fn table_key(self) -> &'static str {
        match self {
            Self::ObservedValue => OBSERVED_VALUE_TABLE_KEY,
            Self::FlowSink => FLOW_SINK_TABLE_KEY,
        }
    }

    fn rows(self, finding: &serde_json::Map<String, Value>) -> Option<&Vec<Value>> {
        match self {
            Self::ObservedValue => finding.get(ACTIVATION)?.get(OBSERVED_VALUES)?.as_array(),
            Self::FlowSink => finding.get(FLOW_SINKS)?.as_array(),
        }
    }

    fn rows_mut(self, finding: &mut serde_json::Map<String, Value>) -> Option<&mut Vec<Value>> {
        match self {
            Self::ObservedValue => finding
                .get_mut(ACTIVATION)?
                .get_mut(OBSERVED_VALUES)?
                .as_array_mut(),
            Self::FlowSink => finding.get_mut(FLOW_SINKS)?.as_array_mut(),
        }
    }
}

/// Moves object rows repeated at least twice into a document-level table when
/// doing so is byte-profitable. Every use of a selected row is replaced by its
/// zero-based table index; unique rows stay inline. A non-object row leaves the
/// surface unindexed (fail closed: the integer-index encoding would otherwise
/// become ambiguous for that document).
fn hoist_indexed_object_rows(
    root: &mut serde_json::Map<String, Value>,
    kind: IndexedRowKind,
) -> Result<Vec<Value>, String> {
    if root.contains_key(kind.table_key()) {
        return Ok(Vec::new());
    }
    let Some(Value::Array(findings)) = root.get_mut("findings") else {
        return Ok(Vec::new());
    };

    let mut counts: Vec<(Value, usize)> = Vec::new();
    let mut count_positions: HashMap<Value, usize> = HashMap::new();
    for finding in findings.iter().filter_map(Value::as_object) {
        if matches!(kind, IndexedRowKind::ObservedValue)
            && let Some(Value::Array(rows)) = finding.get(OBSERVED_VALUES)
            && rows.iter().any(|row| !row.is_object())
        {
            return Ok(Vec::new());
        }
        let Some(rows) = kind.rows(finding) else {
            continue;
        };
        if rows.iter().any(|row| !row.is_object()) {
            return Ok(Vec::new());
        }
        for row in rows {
            if let Some(position) = count_positions.get(row).copied() {
                counts[position].1 += 1;
            } else {
                count_positions.insert(row.clone(), counts.len());
                counts.push((row.clone(), 1));
            }
        }
    }

    let field_overhead = kind.table_key().len() + 5;
    let mut table = Vec::new();
    let mut total_savings = 0usize;
    for (row, count) in counts {
        if count < 2 {
            continue;
        }
        let index = table.len();
        let encoded_len = serde_json::to_string(&row)
            .map_err(|err| format!("failed to measure terse indexed row: {err}"))?
            .len();
        let replacement_savings = count * encoded_len.saturating_sub(index.to_string().len());
        let entry_cost = encoded_len + 1;
        // An integer reference is cheaper in tokens as well as bytes, so a row
        // needs only a positive marginal byte saving. The shared table field is
        // charged once to the complete selected set below.
        if replacement_savings <= entry_cost {
            continue;
        }
        total_savings += replacement_savings.saturating_sub(entry_cost);
        table.push(row);
    }
    if total_savings <= field_overhead {
        return Ok(Vec::new());
    }

    let table_positions: HashMap<Value, usize> = table
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, row)| (row, index))
        .collect();
    for finding in findings.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(rows) = kind.rows_mut(finding) {
            for row in rows.iter_mut() {
                if let Some(index) = table_positions.get(row) {
                    *row = Value::from(*index);
                }
            }
        }
        // The compatibility alias starts as the same value as
        // `activation.observed_values` in the full document. Encode its rows
        // with the same indexes before alias comparison, so an exact alias is
        // still recognized and omitted. If it is not an alias, the same table
        // reference remains lossless and is restored before comparison.
        if matches!(kind, IndexedRowKind::ObservedValue)
            && let Some(Value::Array(rows)) = finding.get_mut(OBSERVED_VALUES)
        {
            for row in rows.iter_mut() {
                if let Some(index) = table_positions.get(row) {
                    *row = Value::from(*index);
                }
            }
        }
    }
    Ok(table)
}

/// Counts only the explanatory repair-card fields the producer owns. Routes
/// and verification commands are intentionally not candidates for prose coding.
fn observe_repair_card_texts(card: &Value, coder: &mut LegendCoder) {
    let Some(entries) = card.as_object() else {
        return;
    };
    for key in REPAIR_CARD_TEXT_FIELDS {
        if let Some(text) = entries.get(key).and_then(Value::as_str) {
            coder.observe(text);
        }
    }
    for key in REPAIR_CARD_TEXT_ARRAYS {
        if let Some(items) = entries.get(key).and_then(Value::as_array) {
            for text in items.iter().filter_map(Value::as_str) {
                coder.observe(text);
            }
        }
    }
    if let Some(text) = entries
        .get("receipt")
        .and_then(|receipt| receipt.get("guidance"))
        .and_then(Value::as_str)
    {
        coder.observe(text);
    }
}

fn code_repair_card_texts(card: &mut Value, coder: &LegendCoder) {
    let Some(entries) = card.as_object_mut() else {
        return;
    };
    for key in REPAIR_CARD_TEXT_FIELDS {
        if let Some(value) = entries.get_mut(key) {
            coder.code_exact_value(value);
        }
    }
    for key in REPAIR_CARD_TEXT_ARRAYS {
        if let Some(items) = entries.get_mut(key).and_then(Value::as_array_mut) {
            for text in items.iter_mut().filter(|entry| entry.is_string()) {
                coder.code_exact_value(text);
            }
        }
    }
    if let Some(guidance) = entries
        .get_mut("receipt")
        .and_then(|receipt| receipt.get_mut("guidance"))
    {
        coder.code_exact_value(guidance);
    }
}

#[derive(Default)]
struct LegendCoder {
    /// Code -> template, in first-appearance order. Emitted at document head.
    legend: Vec<(String, String)>,
    /// Template -> code, for deduplicating repeat appearances.
    by_text: HashMap<String, String>,
    /// Counts on all coded surfaces also reserve literal code-shaped strings.
    counts: HashMap<String, usize>,
    /// Distinct templates in first-appearance order, independent of map order.
    order: Vec<String>,
    /// Each known alias (indexed like [`KNOWN_ALIASES`]) is recorded once,
    /// regardless of the finding count.
    dropped_aliases: [bool; KNOWN_ALIASES.len()],
}

impl LegendCoder {
    fn observe(&mut self, text: &str) {
        let count = self.counts.entry(text.to_string()).or_default();
        if *count == 0 {
            self.order.push(text.to_string());
        }
        *count += 1;
    }

    fn select_legend(&mut self) -> Result<(), String> {
        let mut number = 1usize;
        let mut total_savings = 0usize;
        for text in &self.order {
            let count = self.counts.get(text).copied().unwrap_or(0);
            if count < 2 || text.len() < MIN_LEGEND_TEXT_LEN {
                continue;
            }
            // Reserve every literal on a coded surface, even short strings,
            // so expansion cannot mistake an original literal for a code.
            let code = loop {
                let candidate = format!("E{number:04}");
                if !self.counts.contains_key(&candidate) {
                    break candidate;
                }
                number += 1;
            };
            let encoded_len = serde_json::to_string(text)
                .map_err(|err| format!("failed to render terse JSON: {err}"))?
                .len();
            let code_len = code.len() + 2; // JSON quotes; codes need no escaping.
            let replacement_savings = count.saturating_mul(encoded_len.saturating_sub(code_len));
            let entry_cost = code_len + 1 + encoded_len + 1;
            // Require a standalone margin regardless of encounter order.
            // A tiny byte win can cost more model tokens; every admitted
            // value must fund a whole legend field by itself. The actual
            // field cost is still charged only once to the selected set.
            if replacement_savings <= entry_cost + LEGEND_FIELD_OVERHEAD {
                continue;
            }
            total_savings = total_savings.saturating_add(replacement_savings - entry_cost);
            self.by_text.insert(text.clone(), code.clone());
            self.legend.push((code, text.clone()));
            number += 1;
        }
        // Charge the shared field once to the complete admitted set.
        if total_savings <= LEGEND_FIELD_OVERHEAD {
            self.by_text.clear();
            self.legend.clear();
        }
        Ok(())
    }

    fn code_for(&self, text: &str) -> Option<String> {
        self.by_text.get(text).cloned()
    }

    fn code_exact_value(&self, value: &mut Value) {
        if let Some(code) = value.as_str().and_then(|text| self.code_for(text)) {
            *value = Value::String(code);
        }
    }
}

fn compact_finding(finding: &mut serde_json::Map<String, Value>, coder: &mut LegendCoder) {
    for key in PROSE_ARRAYS {
        let Some(Value::Array(entries)) = finding.get_mut(key) else {
            continue;
        };
        for entry in entries.iter_mut() {
            if let Some(text) = entry.as_str()
                && let Some(code) = coder.code_for(text)
            {
                *entry = Value::String(code);
            }
        }
    }
    if let Some(Value::Object(assertions)) = finding.get_mut(ASSERTION_TEXTS) {
        for value in assertions.values_mut() {
            if let Some(text) = value.as_str()
                && let Some(code) = coder.code_for(text)
            {
                *value = Value::String(code);
            }
        }
    }
    // #13673: a stage summary usually repeats an `evidence` entry verbatim,
    // so the two share one legend code.
    if let Some(Value::Object(ripr)) = finding.get_mut("ripr") {
        for stage in STAGE_ORDER {
            if let Some(Value::Object(stage)) = ripr.get_mut(stage)
                && let Some(summary) = stage.get_mut(RIPR_SUMMARY_KEY)
                && let Some(code) = summary.as_str().and_then(|text| coder.code_for(text))
            {
                *summary = Value::String(code);
            }
        }
    }
    if let Some(Value::Array(rows)) = finding.get_mut(RELATED_TESTS) {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            code_related_test_prose(row, coder);
        }
    }
    if let Some(Value::Array(rows)) = finding.get_mut(FLOW_SINKS) {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(text) = row.get_mut(FLOW_SINK_TEXT) {
                coder.code_exact_value(text);
            }
        }
    }
    for key in REPAIR_CARDS {
        if let Some(card) = finding.get_mut(key) {
            code_repair_card_texts(card, coder);
        }
    }
    drop_same_value_aliases(finding, coder);
}

fn code_related_test_prose(row: &mut serde_json::Map<String, Value>, coder: &LegendCoder) {
    for key in RELATED_TEST_PROSE {
        if let Some(value) = row.get_mut(key)
            && let Some(code) = value.as_str().and_then(|text| coder.code_for(text))
        {
            *value = Value::String(code);
        }
    }
}

/// Moves every related-test core (the [`RELATED_TEST_CORE`] fields a row
/// carries) that appears in two or more rows into one document-level table,
/// in first-appearance order. Each such row drops those fields and records the
/// table index under [`TABLE_ROW_KEY`]; restoring merges the indexed core back
/// into the row. A core seen once and a row without core fields stay
/// verbatim. A `table_row` key is a reference only when the table is present,
/// so a document in which any row already carries a literal `table_row` is
/// left wholly unhoisted (fail closed: no table, every row verbatim).
fn hoist_related_test_cores(root: &mut serde_json::Map<String, Value>) -> Vec<Value> {
    let core_of = |row: &serde_json::Map<String, Value>| -> Option<serde_json::Map<String, Value>> {
        let core: serde_json::Map<String, Value> = RELATED_TEST_CORE
            .iter()
            .filter_map(|key| {
                row.get(*key)
                    .map(|value| ((*key).to_string(), value.clone()))
            })
            .collect();
        (!core.is_empty()).then_some(core)
    };
    let Some(Value::Array(findings)) = root.get_mut("findings") else {
        return Vec::new();
    };
    let literal_reference = findings
        .iter()
        .filter_map(|finding| finding.get(RELATED_TESTS).and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_object)
        .any(|row| row.contains_key(TABLE_ROW_KEY));
    if literal_reference {
        return Vec::new();
    }
    let mut counts: Vec<(serde_json::Map<String, Value>, usize)> = Vec::new();
    for finding in findings.iter().filter_map(Value::as_object) {
        let Some(Value::Array(rows)) = finding.get(RELATED_TESTS) else {
            continue;
        };
        for core in rows.iter().filter_map(Value::as_object).filter_map(core_of) {
            match counts.iter_mut().find(|(seen, _)| *seen == core) {
                Some((_, count)) => *count += 1,
                None => counts.push((core, 1)),
            }
        }
    }
    let table: Vec<serde_json::Map<String, Value>> = counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .map(|(core, _)| core)
        .collect();
    if table.is_empty() {
        return Vec::new();
    }
    for finding in findings.iter_mut().filter_map(Value::as_object_mut) {
        let Some(Value::Array(rows)) = finding.get_mut(RELATED_TESTS) else {
            continue;
        };
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            let Some(index) =
                core_of(row).and_then(|core| table.iter().position(|seen| *seen == core))
            else {
                continue;
            };
            for key in RELATED_TEST_CORE {
                row.remove(key);
            }
            row.insert(TABLE_ROW_KEY.to_string(), Value::from(index));
        }
    }
    table.into_iter().map(Value::Object).collect()
}

/// The `related_tests[].oracle` and `.why` strings, in row order.
fn related_test_prose(finding: &serde_json::Map<String, Value>) -> Vec<&str> {
    let Some(Value::Array(rows)) = finding.get(RELATED_TESTS) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(Value::as_object)
        .flat_map(|row| {
            RELATED_TEST_PROSE
                .iter()
                .filter_map(|key| row.get(*key).and_then(Value::as_str))
        })
        .collect()
}

/// The five `ripr.<stage>.summary` strings, a coded surface since #13673.
fn ripr_stage_summaries(finding: &serde_json::Map<String, Value>) -> Vec<&str> {
    let Some(Value::Object(ripr)) = finding.get("ripr") else {
        return Vec::new();
    };
    STAGE_ORDER
        .iter()
        .filter_map(|stage| ripr.get(*stage))
        .filter_map(|stage| stage.get(RIPR_SUMMARY_KEY))
        .filter_map(Value::as_str)
        .collect()
}

/// Omit only the documented aliases: equal values in unrelated fields do not
/// establish an alias relationship. The kept field is the decoding authority,
/// independent of map order or other coincidentally identical values.
fn drop_same_value_aliases(finding: &mut serde_json::Map<String, Value>, coder: &mut LegendCoder) {
    if let Some(action) = finding.get("suggested_next_action").and_then(Value::as_str)
        && action.len() >= MIN_LEGEND_TEXT_LEN
        && finding.get("recommended_next_step").and_then(Value::as_str) == Some(action)
    {
        finding.remove("suggested_next_action");
        coder.dropped_aliases[0] = true;
    }
    // #13673: the finding-level arrays repeat `activation` verbatim. An empty
    // array costs less than its legend entry, so only non-empty copies drop.
    for (index, key) in [(1, "observed_values"), (2, "missing_discriminators")] {
        let owner = finding
            .get("activation")
            .and_then(|activation| activation.get(key));
        let alias = finding.get(key);
        if let (Some(owner), Some(alias)) = (owner, alias)
            && owner == alias
            && alias.as_array().is_some_and(|items| !items.is_empty())
        {
            finding.remove(key);
            coder.dropped_aliases[index] = true;
        }
    }
    // #13673: `canonical_gap_id` is the same string as `canonical_gap.id`.
    let gap_id = finding.get("canonical_gap_id").and_then(Value::as_str);
    let owner_id = finding
        .get("canonical_gap")
        .and_then(|gap| gap.get("id"))
        .and_then(Value::as_str);
    if gap_id.is_some() && gap_id == owner_id {
        finding.remove("canonical_gap_id");
        coder.dropped_aliases[GAP_ID_ALIAS] = true;
    }
    // #13453: which test established a stage is left to the full profiles.
    // This runs first, so rows that differed only by `tests` still drop.
    if let Some(Value::Array(rows)) = finding.get_mut("evidence_stages") {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            row.remove(STAGE_TESTS_KEY);
        }
    }
    // #13673: `evidence_stages` rows restate `ripr` (stage, state, confidence).
    // A row carrying `basis` (or any extra key) is not a pure restatement, so
    // the whole array stays inline then.
    if finding
        .get("evidence_stages")
        .is_some_and(|rows| stage_rows_restate_ripr(rows, finding.get("ripr")))
    {
        finding.remove("evidence_stages");
        coder.dropped_aliases[STAGES_ALIAS] = true;
    }
}

/// True only when `rows` is exactly the five `{stage,state,confidence}` rows
/// rebuilt from `ripr` in [`STAGE_ORDER`], so restoring is lossless.
fn stage_rows_restate_ripr(rows: &Value, ripr: Option<&Value>) -> bool {
    let (Some(rows), Some(ripr)) = (rows.as_array(), ripr) else {
        return false;
    };
    rows.len() == STAGE_ORDER.len()
        && rows.iter().zip(STAGE_ORDER).all(|(row, stage)| {
            let owner = ripr.get(stage);
            row.as_object().is_some_and(|obj| {
                obj.len() == 3
                    && obj.get("stage").and_then(Value::as_str) == Some(stage)
                    && obj.get("state").is_some()
                    && obj.get("state") == owner.and_then(|o| o.get("state"))
                    && obj.get("confidence").is_some()
                    && obj.get("confidence") == owner.and_then(|o| o.get("confidence"))
            })
        })
}

/// Rewrites a parsed `json-terse` document into the `json` form it encodes, so
/// a command that reads a saved check file sees the same strings and rows in
/// either form. A document without the terse marker is left as it is.
///
/// This is the one production decoder. It refuses a reference it cannot
/// resolve: a table index with no row, and a legend code with no entry in a
/// field that holds only ripr's own sentences or repair instructions. In fields
/// that quote source text (`assertion_texts`, a related test's `oracle`,
/// `flow_sinks[].text`) a code-shaped string may be the original literal, so it
/// stays verbatim there.
pub(crate) fn restore_terse_document(document: &mut Value) -> Result<(), String> {
    if document.get(RENDERING_MODE_KEY).and_then(Value::as_str) != Some(RENDERING_MODE_VALUE) {
        return Ok(());
    }
    let mut findings = match document.get_mut("findings") {
        Some(findings) if findings.is_array() => findings.take(),
        // The caller owns the refusal of a document without findings.
        _ => return Ok(()),
    };
    restore_related_rows_in(&mut findings, document).map_err(|err| unresolved_reference(&err))?;
    for kind in [IndexedRowKind::ObservedValue, IndexedRowKind::FlowSink] {
        restore_indexed_rows_in(&mut findings, document, kind)
            .map_err(|err| unresolved_reference(&err))?;
    }
    let Some(root) = document.as_object_mut() else {
        return Ok(());
    };
    let legend = match root.remove(LEGEND_KEY) {
        Some(Value::Object(legend)) => legend,
        _ => serde_json::Map::new(),
    };
    let dropped = root.remove(DROPPED_ALIASES_KEY).unwrap_or(Value::Null);
    if let Some(findings) = findings.as_array_mut() {
        for finding in findings.iter_mut().filter_map(Value::as_object_mut) {
            expand_finding(finding, &legend).map_err(|err| unresolved_reference(&err))?;
            restore_dropped_aliases(finding, &dropped);
        }
    }
    for key in [
        RENDERING_MODE_KEY,
        RELATED_TEST_TABLE_KEY,
        OBSERVED_VALUE_TABLE_KEY,
        FLOW_SINK_TABLE_KEY,
    ] {
        root.remove(key);
    }
    root.insert("findings".to_string(), findings);
    Ok(())
}

fn unresolved_reference(detail: &str) -> String {
    format!(
        "json-terse check document cannot be restored: {detail}; regenerate the input with the command that wrote it, then rerun"
    )
}

/// Whether a coded field can hold a code-shaped string of its own.
#[derive(Clone, Copy)]
enum CodedField {
    /// ripr's own sentences and repair instructions: never a bare code.
    Prose,
    /// Text quoted from the analyzed source.
    SourceText,
}

/// The shape `LegendCoder::select_legend` assigns: `E` and four or more digits.
fn is_legend_code(text: &str) -> bool {
    text.strip_prefix('E')
        .is_some_and(|digits| digits.len() >= 4 && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn expand_value(
    value: &mut Value,
    legend: &serde_json::Map<String, Value>,
    field: CodedField,
    name: &str,
) -> Result<(), String> {
    let Some(text) = value.as_str() else {
        return Ok(());
    };
    match legend.get(text) {
        Some(template) if template.is_string() => *value = template.clone(),
        None if matches!(field, CodedField::SourceText) || !is_legend_code(text) => {}
        _ => {
            return Err(format!(
                "`{name}` holds the code `{text}`, which has no text in `{LEGEND_KEY}`"
            ));
        }
    }
    Ok(())
}

/// Expands every surface [`compact_finding`] and the tables code.
fn expand_finding(
    finding: &mut serde_json::Map<String, Value>,
    legend: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    use CodedField::{Prose, SourceText};
    for key in PROSE_ARRAYS {
        if let Some(Value::Array(entries)) = finding.get_mut(key) {
            for entry in entries {
                expand_value(entry, legend, Prose, key)?;
            }
        }
    }
    if let Some(Value::Object(assertions)) = finding.get_mut(ASSERTION_TEXTS) {
        for value in assertions.values_mut() {
            expand_value(value, legend, SourceText, ASSERTION_TEXTS)?;
        }
    }
    if let Some(Value::Object(ripr)) = finding.get_mut("ripr") {
        for stage in STAGE_ORDER {
            if let Some(summary) = ripr
                .get_mut(stage)
                .and_then(|stage| stage.get_mut(RIPR_SUMMARY_KEY))
            {
                expand_value(summary, legend, Prose, RIPR_SUMMARY_KEY)?;
            }
        }
    }
    if let Some(Value::Array(rows)) = finding.get_mut(RELATED_TESTS) {
        for row in rows {
            for (key, field) in RELATED_TEST_PROSE.into_iter().zip([SourceText, Prose]) {
                if let Some(value) = row.get_mut(key) {
                    expand_value(value, legend, field, key)?;
                }
            }
        }
    }
    if let Some(Value::Array(rows)) = finding.get_mut(FLOW_SINKS) {
        for row in rows {
            if let Some(text) = row.get_mut(FLOW_SINK_TEXT) {
                expand_value(text, legend, SourceText, FLOW_SINKS)?;
            }
        }
    }
    for card_key in REPAIR_CARDS {
        let Some(card) = finding.get_mut(card_key) else {
            continue;
        };
        for key in REPAIR_CARD_TEXT_FIELDS {
            if let Some(value) = card.get_mut(key) {
                expand_value(value, legend, Prose, &format!("{card_key}.{key}"))?;
            }
        }
        for key in REPAIR_CARD_TEXT_ARRAYS {
            if let Some(Value::Array(items)) = card.get_mut(key) {
                for item in items {
                    expand_value(item, legend, Prose, &format!("{card_key}.{key}"))?;
                }
            }
        }
        if let Some(guidance) = card
            .get_mut("receipt")
            .and_then(|receipt| receipt.get_mut("guidance"))
        {
            let name = format!("{card_key}.receipt.guidance");
            expand_value(guidance, legend, Prose, &name)?;
        }
    }
    Ok(())
}

/// Puts back each declared alias a finding omits, from the owner
/// [`drop_same_value_aliases`] compared it with. A finding without that owner
/// never had the alias dropped, so nothing is invented for it.
fn restore_dropped_aliases(finding: &mut serde_json::Map<String, Value>, dropped: &Value) {
    let declared = dropped.as_array().map(Vec::as_slice).unwrap_or_default();
    for alias in KNOWN_ALIASES {
        if finding.contains_key(alias) || !declared.iter().any(|name| name == alias) {
            continue;
        }
        let owner = match alias {
            "suggested_next_action" => finding.get("recommended_next_step").cloned(),
            "canonical_gap_id" => finding
                .get("canonical_gap")
                .and_then(|gap| gap.get("id"))
                .cloned(),
            "evidence_stages" => finding.get("ripr").and_then(stage_rows_from_ripr),
            _ => finding
                .get(ACTIVATION)
                .and_then(|activation| activation.get(alias))
                .cloned(),
        };
        if let Some(owner) = owner {
            finding.insert(alias.to_string(), owner);
        }
    }
}

/// The five rows [`stage_rows_restate_ripr`] accepts, rebuilt from `ripr`.
fn stage_rows_from_ripr(ripr: &Value) -> Option<Value> {
    STAGE_ORDER
        .iter()
        .map(|stage| {
            let owner = ripr.get(*stage)?;
            Some(serde_json::json!({
                "stage": stage,
                "state": owner.get("state")?,
                "confidence": owner.get("confidence")?,
            }))
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

/// Test-only: expands every terse-coded string back to its full template, so
/// contract tests can assert round-trip equivalence against the `json`
/// document without re-deriving the coding rules.
#[cfg(test)]
pub(crate) fn expand_terse_string(text: &str, legend: &BTreeMap<String, String>) -> String {
    legend
        .get(text)
        .cloned()
        .unwrap_or_else(|| text.to_string())
}

#[cfg(test)]
/// Test-only decoder: merges each `table_row` reference back into its
/// row from `related_test_table`, leaving legend codes unexpanded.
pub(crate) fn restore_related_test_rows(terse: &Value) -> Result<Value, String> {
    let mut findings = terse["findings"].clone();
    restore_related_rows_in(&mut findings, terse)?;
    Ok(findings)
}

#[cfg(test)]
/// Test-only decoder: restores every indexed object-row table, leaving legend
/// codes unexpanded.
pub(crate) fn restore_terse_row_tables(terse: &Value) -> Result<Value, String> {
    let mut findings = terse["findings"].clone();
    restore_related_rows_in(&mut findings, terse)?;
    restore_indexed_rows_in(&mut findings, terse, IndexedRowKind::ObservedValue)?;
    restore_indexed_rows_in(&mut findings, terse, IndexedRowKind::FlowSink)?;
    Ok(findings)
}

fn restore_related_rows_in(findings: &mut Value, terse: &Value) -> Result<(), String> {
    // `table_row` is a reference only when the table is present.
    let Some(table) = terse.get(RELATED_TEST_TABLE_KEY).and_then(Value::as_array) else {
        return Ok(());
    };
    for finding in findings.as_array_mut().ok_or("findings")? {
        let Some(rows) = finding.get_mut(RELATED_TESTS).and_then(Value::as_array_mut) else {
            continue;
        };
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            let Some(index) = row.remove(TABLE_ROW_KEY) else {
                continue;
            };
            let index = index.as_u64().ok_or("table_row is not an index")?;
            let core = usize::try_from(index)
                .ok()
                .and_then(|index| table.get(index))
                .and_then(Value::as_object)
                .ok_or("table_row points outside related_test_table")?;
            for (key, value) in core {
                if row.insert(key.clone(), value.clone()).is_some() {
                    return Err(format!("core field {key} was not removed"));
                }
            }
        }
    }
    Ok(())
}

fn restore_indexed_rows_in(
    findings: &mut Value,
    terse: &Value,
    kind: IndexedRowKind,
) -> Result<(), String> {
    let table = terse.get(kind.table_key()).and_then(Value::as_array);
    fn restore_slice(
        rows: &mut [Value],
        table: Option<&Vec<Value>>,
        kind: IndexedRowKind,
    ) -> Result<(), String> {
        for row in rows.iter_mut() {
            // Without a table the surface was left unindexed, so only an integer
            // row, which no producer writes, shows that the table was lost.
            if row.is_object() || (table.is_none() && !row.is_u64()) {
                continue;
            }
            let index = row.as_u64().ok_or_else(|| {
                format!("{} row is not an object or table index", kind.table_key())
            })?;
            let replacement = usize::try_from(index)
                .ok()
                .and_then(|index| table?.get(index))
                .ok_or_else(|| format!("{} row index is outside its table", kind.table_key()))?;
            *row = replacement.clone();
        }
        Ok(())
    }

    for finding in findings.as_array_mut().ok_or("findings")? {
        let Some(finding) = finding.as_object_mut() else {
            continue;
        };
        if let Some(rows) = kind.rows_mut(finding) {
            restore_slice(rows, table, kind)?;
        }
        if matches!(kind, IndexedRowKind::ObservedValue)
            && let Some(Value::Array(rows)) = finding.get_mut(OBSERVED_VALUES)
        {
            restore_slice(rows, table, kind)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
