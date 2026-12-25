//! Each pilot sample pools picks from one corpus. Pair that corpus independently
//! so another corpus changing its judge cannot hide a same-rule regression.

use super::{MetricDef, RunContext, compare_sample_rows, is_worse};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Samples<'a> = BTreeMap<Option<&'a str>, Option<&'a Value>>;

fn samples_by_corpus(row: &Value) -> Samples<'_> {
    let mut samples = BTreeMap::new();
    for sample in row["samples"].as_array().into_iter().flatten() {
        let corpus = sample["repo"].as_str().filter(|name| {
            // The native adapter historically rendered absent versions as "unknown".
            let version = name.strip_prefix("pilot-ranking corpus ").unwrap_or(name);
            !version.trim().is_empty() && *name != "pilot-ranking corpus unknown"
        });
        samples
            .entry(corpus)
            .and_modify(|s| *s = None)
            .or_insert(Some(sample));
    }
    samples
}

fn rule(sample: &Value) -> Option<&str> {
    sample["scoring_rule_id"]
        .as_str()
        .filter(|rule| !rule.trim().is_empty())
}

fn paired_row(def: &MetricDef, samples: Vec<&Value>) -> Value {
    let worst = samples
        .iter()
        .filter_map(|s| s["value"].as_f64())
        .reduce(|a, b| if is_worse(def, b, a) { b } else { a });
    json!({"samples": samples, "value": worst})
}

pub(super) fn compare(
    def: &MetricDef,
    row: &Value,
    base_row: &Value,
    context: &RunContext,
    baseline: &Value,
) -> Value {
    let before = samples_by_corpus(base_row);
    let current = samples_by_corpus(row);
    let corpora: BTreeSet<_> = before.keys().chain(current.keys()).copied().collect();
    let mut baseline_samples = Vec::new();
    let mut current_samples = Vec::new();
    let mut excluded = Vec::new();
    let mut missing = Vec::new();
    let mut new = Vec::new();
    for corpus in corpora {
        let reason = match (corpus, before.get(&corpus), current.get(&corpus)) {
            (None, _, _) => "missing pilot corpus identity".to_string(),
            (_, Some(None), _) => "duplicate baseline samples for this corpus".to_string(),
            (_, _, Some(None)) => "duplicate current samples for this corpus".to_string(),
            (Some(name), None, _) => {
                new.push(name);
                "corpus absent from baseline".to_string()
            }
            (Some(name), _, None) => {
                missing.push(name);
                "corpus absent from current report".to_string()
            }
            (_, Some(Some(b)), Some(Some(c))) => {
                let (old, now) = (rule(b), rule(c));
                if old.is_some() && old == now {
                    baseline_samples.push(*b);
                    current_samples.push(*c);
                    continue;
                }
                format!(
                    "pilot scoring rule identity: baseline {}, current {}",
                    old.unwrap_or("missing"),
                    now.unwrap_or("missing")
                )
            }
        };
        excluded.push((corpus.unwrap_or("(missing corpus)"), reason));
    }
    if current_samples.is_empty() {
        let mut reason = "no corpus with comparable pilot scoring rule identity".to_string();
        for (corpus, detail) in &excluded {
            reason.push_str(&format!("; {corpus}: {detail}"));
        }
        return json!({"comparable": false, "value": base_row["value"],
            "reason": reason, "new_repos": new, "missing_repos": missing});
    }
    let mut comparison = compare_sample_rows(
        def,
        &paired_row(def, current_samples),
        &paired_row(def, baseline_samples),
        context,
        baseline,
    );
    comparison["new_repos"] = json!(new);
    comparison["missing_repos"] = json!(missing);
    if !excluded.is_empty() {
        comparison["uncompared_repos"] = excluded
            .into_iter()
            .map(|(repo, reason)| json!({"repo": repo, "reason": reason}))
            .collect();
    }
    comparison
}
