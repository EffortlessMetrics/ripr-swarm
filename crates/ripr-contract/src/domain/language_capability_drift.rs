//! Drift gate between the capability table and `docs/status/SUPPORT_TIERS.md`.
//!
//! The table is the machine authority for what each language/framework/mode
//! can establish; the support map is the human tier statement. This gate keeps
//! the two from diverging in either direction: a documented tier must equal
//! the ceiling of every cell bound to its row, and every cell must be bound to
//! exactly one documented row, so a new cell cannot appear without an explicit
//! documented disposition. It never promotes a tier.

use super::language_capability::{
    CAPABILITY_CELLS, CapabilityCell, REGISTRY_END, SupportState, TierCeiling, cell_id,
    render_registry_block,
};

/// One support-map row and the explicit cell identities it governs. A cell is
/// never bound by pattern, so a new cell needs a deliberate documented row.
struct Binding {
    row: &'static str,
    cells: &'static [&'static str],
}

const BINDINGS: &[Binding] = &[
    Binding {
        row: "Rust static exposure loop",
        cells: &["rust/any/diff/static_facts", "rust/any/repo/static_facts"],
    },
    Binding {
        row: "Rust gap repair loop",
        cells: &["rust/any/diff/repair_routing"],
    },
    Binding {
        row: "TypeScript and JavaScript preview",
        cells: &[
            "typescript/any/diff/static_facts",
            "typescript/any/repo/static_facts",
            "typescript/any/diff/repair_routing",
            "javascript/any/diff/static_facts",
            "javascript/any/repo/static_facts",
            "javascript/any/diff/repair_routing",
        ],
    },
    Binding {
        row: "Python repair routing",
        cells: &[
            "python/pytest/diff/repair_routing",
            "python/unittest/diff/repair_routing",
        ],
    },
    Binding {
        row: "Python preview static facts",
        cells: &[
            "python/any/diff/static_facts",
            "python/any/repo/static_facts",
        ],
    },
    Binding {
        row: "Perl repair routing",
        cells: &[
            "perl/any/diff/static_facts",
            "perl/any/repo/static_facts",
            "perl/any/diff/repair_routing",
        ],
    },
    Binding {
        row: "Go diff gaps",
        cells: &[
            "go/any/diff/static_facts",
            "go/any/repo/static_facts",
            "go/any/diff/repair_routing",
        ],
    },
];

impl Binding {
    fn governs(&self, cell: &CapabilityCell) -> bool {
        self.cells.contains(&cell_id(cell).as_str())
    }
}

/// Rows of the "Current Support Map" table as (capability, tier text).
fn support_map(doc: &str) -> Vec<(String, String)> {
    let mut in_section = false;
    let mut rows = Vec::new();
    for line in doc.lines() {
        if line.starts_with("## ") {
            in_section = line.trim() == "## Current Support Map";
            continue;
        }
        if !in_section || !line.starts_with('|') {
            continue;
        }
        let mut columns = line.trim().trim_matches('|').split('|');
        let (Some(name), Some(tier)) = (columns.next(), columns.next()) else {
            continue;
        };
        let name = name.trim();
        if name == "Capability" || name.starts_with("---") {
            continue;
        }
        rows.push((name.to_string(), tier.trim().trim_matches('`').to_string()));
    }
    rows
}

fn documented_tier(text: &str) -> Option<TierCeiling> {
    match text {
        "usable alpha" => Some(TierCeiling::UsableAlpha),
        "preview" => Some(TierCeiling::Preview),
        _ => None,
    }
}

/// Every way the table and the support map disagree, one sentence each.
fn drift_violations(doc: &str, cells: &[CapabilityCell], bindings: &[&Binding]) -> Vec<String> {
    let rows = support_map(doc);
    let mut violations = Vec::new();
    for binding in bindings {
        let matching: Vec<&(String, String)> = rows
            .iter()
            .filter(|(name, _)| name == binding.row)
            .collect();
        let [(_, tier_text)] = matching.as_slice() else {
            violations.push(format!(
                "support map has {} rows named `{}`, expected exactly 1",
                matching.len(),
                binding.row
            ));
            continue;
        };
        let Some(tier) = documented_tier(tier_text) else {
            violations.push(format!(
                "row `{}` has tier `{tier_text}`, which no capability cell can carry",
                binding.row
            ));
            continue;
        };
        let governed: Vec<&CapabilityCell> =
            cells.iter().filter(|cell| binding.governs(cell)).collect();
        for id in binding.cells {
            if !cells.iter().any(|cell| cell_id(cell) == *id) {
                violations.push(format!(
                    "row `{}` binds `{id}`, which is not a capability cell",
                    binding.row
                ));
            }
        }
        for cell in governed {
            if cell.tier_ceiling != tier {
                violations.push(format!(
                    "cell {} has ceiling {} but row `{}` documents {}",
                    cell_id(cell),
                    cell.tier_ceiling.as_str(),
                    binding.row,
                    tier.as_str()
                ));
            }
        }
    }
    for cell in cells {
        let bound = bindings
            .iter()
            .filter(|binding| binding.governs(cell))
            .count();
        if bound != 1 {
            violations.push(format!(
                "cell {} is bound to {bound} support-map rows, expected exactly 1",
                cell_id(cell)
            ));
        }
    }
    violations
}

/// The marker block as written in the doc, or why it cannot be read.
fn documented_registry_block(doc: &str) -> Result<&str, String> {
    let begin = doc.matches("<!-- capability-registry:begin").count();
    let end = doc.matches(REGISTRY_END).count();
    if begin != 1 || end != 1 {
        return Err(format!(
            "expected exactly one capability-registry begin/end marker pair, found {begin}/{end}; keep exactly one pair in the doc"
        ));
    }
    let start = doc.find("<!-- capability-registry:begin").ok_or_else(|| {
        "begin marker missing; add the `<!-- capability-registry:begin` marker back to the doc"
            .to_string()
    })?;
    let stop = doc.find(REGISTRY_END).ok_or_else(|| {
        "end marker missing; add the capability-registry end marker back to the doc".to_string()
    })? + REGISTRY_END.len();
    doc.get(start..stop)
        .filter(|_| start < stop)
        .ok_or_else(|| "end marker precedes begin marker; move the capability-registry end marker below the begin marker in the doc".to_string())
}

/// Empty when the documented block equals the rendering of the table.
fn registry_block_violations(doc: &str, cells: &[CapabilityCell], path: &str) -> Vec<String> {
    let expected = render_registry_block(cells);
    match documented_registry_block(doc) {
        Err(reason) => vec![reason],
        Ok(actual) if actual == expected => Vec::new(),
        Ok(_) => vec![format!(
            "the generated capability-registry block in {path} is stale; replace it with:\n{expected}"
        )],
    }
}

/// Cell identities the preview guide's prose says are `not_proven`, in the
/// form `<cell id> is|are|remains|stays not_proven`. Backticks and emphasis
/// markers are ignored and whitespace (hard wraps) is collapsed first, so
/// neither can hide a claim. Every cell id earlier in the same sentence
/// ("`a` and `b` are not_proven") is a claimed subject. The prose may only say
/// this of a cell the registry lacks or holds at `not_proven`. Narrow by
/// design: statements without a cell-id subject are not inspected.
fn prose_not_proven_claims(prose: &str) -> Vec<String> {
    let plain: String = prose
        .chars()
        .filter(|c| !matches!(c, '`' | '*'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut claims = Vec::new();
    for (at, _) in plain.match_indices("not_proven") {
        let head = plain.get(..at).unwrap_or_default().trim_end();
        let Some((before, verb)) = head.rsplit_once(' ') else {
            continue;
        };
        if !matches!(verb, "is" | "are" | "remains" | "stays") {
            continue;
        }
        let sentence = before
            .rfind(['.', ';', ':'])
            .map_or(before, |i| before.get(i + 1..).unwrap_or_default());
        for word in sentence.split(|c: char| {
            !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '/')
        }) {
            if word.matches('/').count() == 3 {
                claims.push(word.to_string());
            }
        }
    }
    claims
}

/// Every way the preview guide's registry-owned statements disagree with the
/// registry: a stale or missing generated block, a tier word the block owns
/// written into the prose, or a `not_proven` claim about a cell the registry
/// holds at another state. Narrative prose that names no per-cell state is not
/// inspected.
fn preview_guide_violations(doc: &str, cells: &[CapabilityCell]) -> Vec<String> {
    let mut violations = registry_block_violations(doc, cells, PREVIEW_GUIDE);
    let Some(prose) = documented_registry_block(doc)
        .ok()
        .and_then(|block| doc.replacen(block, "", 1).into())
    else {
        return violations;
    };
    // Hard-wrapped prose must not hide a tier word across a line break.
    let prose = prose.split_whitespace().collect::<Vec<_>>().join(" ");
    let lowered = prose.to_ascii_lowercase();
    if lowered.contains("usable alpha") || lowered.contains("usable_alpha") {
        violations.push(format!(
            "{PREVIEW_GUIDE} prose states a `usable alpha` tier; per-cell tiers belong to the generated registry block only"
        ));
    }
    for claim in prose_not_proven_claims(&prose) {
        let held = cells.iter().find(|cell| cell_id(cell) == claim);
        if let Some(cell) = held.filter(|cell| cell.state != SupportState::NotProven) {
            violations.push(format!(
                "{PREVIEW_GUIDE} says `{claim} is not_proven` but the registry holds it at {}",
                cell.state.as_str()
            ));
        }
    }
    violations
}

const PREVIEW_GUIDE: &str = "docs/LANGUAGE_ADAPTER_PREVIEW.md";

fn current_preview_guide() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/LANGUAGE_ADAPTER_PREVIEW.md");
    std::fs::read_to_string(&path).unwrap_or_default()
}

fn current_support_tiers() -> String {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/status/SUPPORT_TIERS.md");
    std::fs::read_to_string(&path).unwrap_or_default()
}

#[cfg(test)]
mod tests;
