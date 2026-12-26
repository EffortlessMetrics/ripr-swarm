//! A second reading of the same checked mutants. Strict scoring still requires
//! one (class, owner) pair and never consumes this view.
use super::{CANONICAL_PRECISE, Record, RepoRun, rate, synthetic_diff::AMBIGUOUS_VERDICT};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Diagnostic precedence only. Any exposed finding must be visible, and a
/// weaker or unknown reading takes precedence over a confident gap.
pub(super) const ORDER: &[&str] = &[
    "exposed",
    "weakly_exposed",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
    "reachable_unrevealed",
    "no_static_path",
];

impl Record {
    pub(super) fn best_class(&self) -> Option<&str> {
        match self.disposition.as_str() {
            CANONICAL_PRECISE if ORDER.contains(&self.verdict_token.as_str()) => {
                Some(&self.verdict_token)
            }
            AMBIGUOUS_VERDICT => self.ambiguous_best_class,
            _ => None,
        }
    }
}

pub(super) fn summary(repos: &[&RepoRun]) -> Value {
    let mut counts: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut excluded: BTreeMap<&str, usize> = BTreeMap::new();
    let mut classified = 0usize;
    let mut from_ambiguous = 0;
    let mut missed_total = 0;
    for record in repos.iter().flat_map(|repo| &repo.records) {
        missed_total += usize::from(record.outcome == "missed");
        let Some(class) = record.best_class() else {
            let reason = if record.disposition == CANONICAL_PRECISE {
                "unrecognized_classification"
            } else {
                &record.disposition
            };
            *excluded.entry(reason).or_default() += 1;
            continue;
        };
        classified += 1;
        from_ambiguous += usize::from(record.disposition == AMBIGUOUS_VERDICT);
        *counts
            .entry(class)
            .or_default()
            .entry(&record.outcome)
            .or_default() += 1;
    }
    let exposed = |outcome: &str| {
        counts
            .get("exposed")
            .and_then(|row| row.get(outcome))
            .copied()
            .unwrap_or(0)
    };
    let missed = exposed("missed");
    let total = missed + exposed("caught");
    json!({
        "claim_boundary": "For complete checks, count each mutant at most once under the first matching static class in table order, across all owners on the mutated lines. Caught and missed are mutation-tool outcomes. This diagnostic leaves strict agreement and recall unchanged.",
        "class_order": ORDER,
        "classified": classified,
        "from_ambiguous_verdict": from_ambiguous,
        "excluded": excluded,
        "verdict_tokens_by_outcome": counts,
        "exposed_on_missed": {
            "missed_with_exposed": missed,
            "mutants_with_exposed": total,
            "share_of_exposed": rate(missed, total),
            "missed_total": missed_total,
        },
    })
}

pub(super) fn markdown(best: &Value) -> String {
    let mut out = String::from("\n### Best class on the mutated lines\n\n");
    if let Some(boundary) = best["claim_boundary"].as_str() {
        out.push_str(&format!("{boundary}\n\n"));
    }
    let excluded: u64 = best["excluded"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(Value::as_u64)
        .sum();
    out.push_str(&format!(
        "**Classified** {} (including {} from `ambiguous_verdict`) · **Excluded** {excluded}\n\n",
        best["classified"], best["from_ambiguous_verdict"]
    ));
    out.push_str("| Static class | Caught | Missed |\n| --- | --- | --- |\n");
    for class in best["class_order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let row = &best["verdict_tokens_by_outcome"][class];
        out.push_str(&format!(
            "| `{class}` | {} | {} |\n",
            row["caught"].as_u64().unwrap_or(0),
            row["missed"].as_u64().unwrap_or(0)
        ));
    }
    let metric = &best["exposed_on_missed"];
    let missed = &metric["missed_with_exposed"];
    if let Some(rate) = metric["share_of_exposed"].as_f64() {
        out.push_str(&format!(
            "\nThe mutation tool missed {missed} of {} mutants with any `exposed` finding ({:.1}%). ",
            metric["mutants_with_exposed"], rate * 100.0
        ));
    } else {
        out.push_str(
            "\nThe missed share among mutants with any `exposed` finding is n/a (none observed). ",
        );
    }
    out.push_str(&format!(
        "Across all {} recorded misses, including those without a class, {missed} had an observed `exposed` finding.\n",
        metric["missed_total"]
    ));
    out
}
