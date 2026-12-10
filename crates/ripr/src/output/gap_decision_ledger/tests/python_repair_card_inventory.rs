//! Per-fixture inventory of the Python repair cards in the fixture corpus.
//!
//! Each `fixtures/python*/expected/check.json` that carries a
//! `python_repair_card` declares, beside it in `repair-cards.txt`, how many of
//! its cards fall in each oracle-alignment bucket. A golden re-bless that
//! moves a card between buckets, or adds or drops one, must edit that
//! fixture's declaration in the same change, so the movement stays an explicit
//! reviewed edit and never rides in on a regenerated `check.json` alone.
//!
//! The declaration is per fixture on purpose (#18813). It replaced one
//! corpus-wide `(direct, unknown, orthogonal, family_selection)` tuple that
//! every new Python fixture had to bump, which made independent fixture PRs
//! conflict on one line and land one at a time. The per-record eligibility
//! checks below are unchanged.

use super::*;
use std::collections::BTreeMap;

const DECLARATION_FILE: &str = "repair-cards.txt";

/// Buckets in declaration order. `no_strong_oracle` is the corpus tuple's
/// former `unknown` entry.
const BUCKETS: [&str; 5] = [
    "direct",
    "direct_through_module",
    "no_strong_oracle",
    "orthogonal",
    "family_selection",
];

type Buckets = BTreeMap<&'static str, usize>;

#[test]
fn python_repair_card_corpus_pins_alignment_inventory() -> Result<(), String> {
    let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "workspace root missing".to_string())?
        .join("fixtures");
    let mut drift = Vec::new();
    let mut fixtures_with_cards = 0usize;
    for entry in fs::read_dir(&fixture_root).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("python") {
            continue;
        }
        let check = entry.path().join("expected/check.json");
        let derived = if check.is_file() {
            fixture_repair_card_buckets(&name, &check)?
        } else {
            Buckets::new()
        };
        let declaration = entry.path().join(DECLARATION_FILE);
        let declared = if declaration.is_file() {
            let text = fs::read_to_string(&declaration).map_err(|error| error.to_string())?;
            parse_repair_card_declaration(&text)
                .map_err(|error| format!("fixtures/{name}/{DECLARATION_FILE}: {error}"))?
        } else {
            Buckets::new()
        };
        if !derived.is_empty() {
            fixtures_with_cards += 1;
        }
        if derived != declared {
            drift.push(format!(
                "fixtures/{name}/{DECLARATION_FILE}: declared {} but expected/check.json carries {}",
                render_buckets(&declared),
                render_buckets(&derived)
            ));
        }
    }
    // A missing or emptied corpus must not pass by comparing nothing.
    if fixtures_with_cards == 0 {
        return Err("no Python fixture carries a repair card; corpus not found".to_string());
    }
    if !drift.is_empty() {
        drift.sort();
        return Err(format!(
            "Python repair-card inventory drift; update each fixture's {DECLARATION_FILE} \
             (omit it when the fixture carries no card) and say why in the fixture's \
             expected/CHANGELOG.md:\n{}",
            drift.join("\n")
        ));
    }
    Ok(())
}

/// Counts one fixture's repair cards by alignment bucket, checking that each
/// card produces exactly one ledger record and that the record's agent-packet
/// eligibility matches its bucket.
fn fixture_repair_card_buckets(name: &str, check: &Path) -> Result<Buckets, String> {
    let text = fs::read_to_string(check).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: name.to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: check.display().to_string(),
        records_json: Ok(text),
    });
    let repair_card_findings: Vec<&Value> = value
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|finding| finding.get("python_repair_card").is_some())
        .collect();
    let mut source_ids = BTreeSet::new();
    for finding in &repair_card_findings {
        let canonical_gap_id = string_at(finding, &["python_repair_card", "canonical_gap_id"])
            .or_else(|| string_at(finding, &["canonical_gap_id"]))
            .ok_or_else(|| format!("repair card has no canonical gap id: {name}"))?;
        insert_unique_python_repair_card_source_id(&mut source_ids, canonical_gap_id, name)?;
    }
    require_one_record_per_python_repair_card(&report.records, &source_ids, name)?;
    let mut buckets = Buckets::new();
    for finding in repair_card_findings {
        let pair = (
            string_at(finding, &["oracle_alignment"]),
            string_at(finding, &["alignment_reason"]),
        );
        let canonical_gap_id = string_at(finding, &["python_repair_card", "canonical_gap_id"])
            .or_else(|| string_at(finding, &["canonical_gap_id"]))
            .ok_or_else(|| format!("repair card has no canonical gap id: {name}"))?;
        let record = report
            .records
            .iter()
            .find(|record| record.canonical_gap_id == canonical_gap_id)
            .ok_or_else(|| {
                format!("repair card record missing from ledger: {name}/{canonical_gap_id}")
            })?;
        let eligible = projection_eligible(record, "agent_packet");
        let (bucket, must_be_eligible) = match pair {
            (Some("direct"), Some("strong_oracle_observes_owner_name"))
            | (Some("direct"), Some("strong_oracle_observes_owner_method_on_bound_receiver")) => {
                ("direct", true)
            }
            (Some("unknown"), Some("no_strong_oracle")) => ("no_strong_oracle", true),
            // #16973: a strong oracle on `src.lib.months(...)` through
            // `import src.lib` aligns directly, but the ledger has no
            // delegatable route for that pair, so the card stays out of
            // agent packets (fail-closed).
            (Some("direct"), Some("strong_oracle_observes_owner_call_through_module")) => {
                ("direct_through_module", false)
            }
            (_, Some("no_family_relevant_assertion"))
            | (Some("unknown"), Some("other_behavior_assertion_passed_over")) => {
                ("family_selection", false)
            }
            (Some("orthogonal"), Some("strong_oracle_observes_different_sink"))
            | (Some("orthogonal"), Some("other_behavior_assertion_passed_over")) => {
                ("orthogonal", false)
            }
            other => {
                return Err(format!(
                    "unexpected repair-card alignment in {name}: {other:?}"
                ));
            }
        };
        if eligible != must_be_eligible {
            let verdict = if eligible { "eligible" } else { "denied" };
            return Err(format!("{bucket} fixture {verdict}: {name}"));
        }
        *buckets.entry(bucket).or_insert(0) += 1;
    }
    Ok(buckets)
}

/// Parses `<bucket> = <count>` lines; `#` starts a comment line. Fails
/// closed on an unknown bucket, a repeated bucket, a zero count (omit the
/// line instead) or a declaration with no bucket (delete the file instead).
fn parse_repair_card_declaration(text: &str) -> Result<Buckets, String> {
    let mut buckets = Buckets::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line_number = index + 1;
        let (key, count) = line
            .split_once('=')
            .ok_or_else(|| format!("line {line_number}: expected `<bucket> = <count>`"))?;
        let key = key.trim();
        let bucket = BUCKETS
            .iter()
            .copied()
            .find(|bucket| *bucket == key)
            .ok_or_else(|| {
                format!(
                    "line {line_number}: unknown bucket `{key}`; known: {}",
                    BUCKETS.join(", ")
                )
            })?;
        let count: usize = count
            .trim()
            .parse()
            .map_err(|_| format!("line {line_number}: `{bucket}` count is not a whole number"))?;
        if count == 0 {
            return Err(format!(
                "line {line_number}: `{bucket}` is zero; omit the line"
            ));
        }
        if buckets.insert(bucket, count).is_some() {
            return Err(format!("line {line_number}: `{bucket}` repeats"));
        }
    }
    if buckets.is_empty() {
        return Err("declares no repair card; delete the file".to_string());
    }
    Ok(buckets)
}

fn render_buckets(buckets: &Buckets) -> String {
    if buckets.is_empty() {
        return "no repair card".to_string();
    }
    BUCKETS
        .iter()
        .filter_map(|bucket| {
            buckets
                .get(bucket)
                .map(|count| format!("{bucket} = {count}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[test]
fn python_repair_card_declaration_parses_buckets_in_any_order() -> Result<(), String> {
    let parsed = parse_repair_card_declaration("# note\n\northogonal = 2\ndirect = 1\n")?;
    let expected = Buckets::from([("direct", 1), ("orthogonal", 2)]);
    if parsed != expected {
        return Err(format!("parsed {parsed:?}, expected {expected:?}"));
    }
    if render_buckets(&parsed) != "direct = 1, orthogonal = 2" {
        return Err(format!("rendered {}", render_buckets(&parsed)));
    }
    Ok(())
}

#[test]
fn python_repair_card_declaration_fails_closed() -> Result<(), String> {
    let cases = [
        ("unknown = 1\n", "unknown bucket `unknown`"),
        ("direct = 1\ndirect = 2\n", "`direct` repeats"),
        ("direct = 0\n", "`direct` is zero"),
        ("direct = -1\n", "not a whole number"),
        ("direct 1\n", "expected `<bucket> = <count>`"),
        ("# only a comment\n", "declares no repair card"),
    ];
    for (text, needle) in cases {
        let error = parse_repair_card_declaration(text)
            .err()
            .ok_or_else(|| format!("declaration {text:?} parsed"))?;
        if !error.contains(needle) {
            return Err(format!(
                "declaration {text:?}: error {error:?} lacks {needle:?}"
            ));
        }
    }
    Ok(())
}
