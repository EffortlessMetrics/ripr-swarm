//! Offline index of retained evidence for #6312. An artifact is an owner and
//! location, not a new semantic case when another report cites the same source.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

mod fixtures;
mod panels;
mod publish;
mod retained;
#[cfg(test)]
mod tests;

type Checked<T> = Result<T, String>;
const UNKNOWN: &str = "unknown";

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    ReuseDirectly,
    AdaptAsLanguagePack,
    RetainAsLinkedRuntimeEvidence,
    RetainAsHistorical,
    RetainAsOutputContractOnly,
    RequiresIndependentJudgment,
    OutOfScopeWithReason,
}

#[derive(Serialize)]
struct Artifact {
    artifact_id: String,
    path: String,
    source: String,
    language: String,
    artifact_kind: &'static str,
    subject_class: &'static str,
    truth_authority: String,
    product_output_authority: String,
    runtime_evidence_authority: String,
    capability_authority: String,
    provenance: String,
    approximation_or_defect: Option<String>,
    concept_families: Vec<String>,
    disposition: Disposition,
    limitation: String,
}

impl Artifact {
    fn new(
        path: &str,
        locator: &str,
        source: &str,
        language: &str,
        kind: &'static str,
        class: &'static str,
        disposition: Disposition,
    ) -> Self {
        let id = if locator.is_empty() {
            path.to_owned()
        } else {
            format!("{path}#{locator}")
        };
        Self {
            artifact_id: id.clone(),
            path: path.into(),
            source: source.into(),
            language: language.into(),
            artifact_kind: kind,
            subject_class: class,
            truth_authority: UNKNOWN.into(),
            product_output_authority: UNKNOWN.into(),
            runtime_evidence_authority: UNKNOWN.into(),
            capability_authority: UNKNOWN.into(),
            provenance: id,
            approximation_or_defect: None,
            concept_families: Vec::new(),
            disposition,
            limitation: "Retained repository material; no fresh execution or adjudication.".into(),
        }
    }
}

#[derive(Serialize)]
struct Inventory {
    schema_version: u32,
    artifacts: BTreeMap<String, Artifact>,
    /// All citations of the same source share one index entry. This is not an
    /// accuracy denominator: a source can be a fixture, a repo, or a report.
    source_artifacts: BTreeMap<String, Vec<String>>,
    /// Preserve every claimed owner and its original statement for inspection.
    overlapping_truth_owners: BTreeMap<String, BTreeMap<String, String>>,
    limitations: Vec<&'static str>,
}

struct Collector<'a> {
    root: &'a Path,
    artifacts: BTreeMap<String, Artifact>,
    checked: BTreeSet<String>,
}

impl<'a> Collector<'a> {
    fn new(root: &'a Path) -> Self {
        Self {
            root,
            artifacts: BTreeMap::new(),
            checked: BTreeSet::new(),
        }
    }

    fn require(&mut self, path: &str) -> Checked<PathBuf> {
        if !self.checked.contains(path) {
            if path.chars().any(char::is_control)
                || path.contains(['\\', ':', '#'])
                || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(format!("unsafe artifact path: {path}"));
            }
            let mut prefix = self.root.to_owned();
            for part in path.split('/') {
                prefix.push(part);
                let info = fs::symlink_metadata(&prefix)
                    .map_err(|_io_error| format!("missing or unreadable artifact: {path}"))?;
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        return Err(format!("reparse point in artifact path: {path}"));
                    }
                }
                if info.is_symlink() {
                    return Err(format!("symlinked artifact path: {path}"));
                }
            }
            self.checked.insert(path.to_owned());
        }
        Ok(self.root.join(path))
    }

    fn children(&mut self, path: &str) -> Checked<Vec<String>> {
        let dir = self.require(path)?;
        self.children_of_existing_dir(path, dir)
    }

    /// Like [`Self::children`], but an absent directory is an empty listing.
    /// `read_evidence_promotion_corpus` treats a missing split `cases/` tree
    /// the same way, so inventory collection must not fail before it runs.
    fn children_if_present(&mut self, path: &str) -> Checked<Vec<String>> {
        let joined = self.root.join(path);
        if !joined.is_dir() {
            return Ok(Vec::new());
        }
        self.children_of_existing_dir(path, joined)
    }

    fn children_of_existing_dir(&mut self, path: &str, dir: PathBuf) -> Checked<Vec<String>> {
        let mut result = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| format!("list {path}: {e}"))? {
            let name = entry
                .map_err(|e| format!("list {path}: {e}"))?
                .file_name()
                .into_string()
                .map_err(|_raw_name| format!("non-UTF-8 entry under {path}"))?;
            result.push(format!("{path}/{name}"));
        }
        result.sort();
        for child in &result {
            self.require(child)?;
        }
        Ok(result)
    }

    // Delegated loaders may walk a whole subject before returning its rows.
    // Inspect links before allowing a loader to follow any directory entry.
    fn check_tree(&mut self, dir: &str) -> Checked<()> {
        let mut pending = vec![dir.to_owned()];
        while let Some(parent) = pending.pop() {
            for path in self.children(&parent)? {
                if self.require(&path)?.is_dir() {
                    pending.push(path);
                }
            }
        }
        Ok(())
    }

    fn json(&mut self, path: &str) -> Checked<Value> {
        let bytes =
            fs::read_to_string(self.require(path)?).map_err(|e| format!("read {path}: {e}"))?;
        crate::python_judged_panel::parse_json_without_duplicate_keys(&bytes)
            .map_err(|e| format!("parse {path}: {e}"))
    }

    #[cfg(test)]
    pub(super) fn contains_artifact(&self, id: &str) -> bool {
        self.artifacts.contains_key(id)
    }

    fn add(&mut self, mut row: Artifact) -> Checked<()> {
        self.require(&row.path)?;
        row.concept_families.sort();
        row.concept_families.dedup();
        let id = row.artifact_id.clone();
        if self.artifacts.contains_key(&id) {
            return Err(format!("duplicate artifact: {id}"));
        }
        self.artifacts.insert(id, row);
        Ok(())
    }

    fn finish(self) -> Inventory {
        let mut sources = BTreeMap::<String, Vec<String>>::new();
        let mut owners = BTreeMap::<String, BTreeMap<String, String>>::new();
        for (id, row) in &self.artifacts {
            sources
                .entry(row.source.clone())
                .or_default()
                .push(id.clone());
            if row.truth_authority != UNKNOWN {
                owners
                    .entry(row.source.clone())
                    .or_default()
                    .insert(id.clone(), row.truth_authority.clone());
            }
        }
        owners.retain(|_, group| group.len() > 1);
        Inventory {
            schema_version: 1,
            artifacts: self.artifacts,
            source_artifacts: sources,
            overlapping_truth_owners: owners,
            limitations: vec![
                "Sources are grouped by explicit identity; artifacts and related behavior families do not share a denominator.",
                "Retained reports and receipts represent their recorded subjects and runs. The inventory does not execute an analyzer, replay, mutation tool, or external corpus.",
                "Unknown authority stays unresolved. Overlapping truth owners are listed individually without resolving agreement or disagreement.",
                "No repository-owned perl-corpus checkout or case manifest is declared. External corpus discussions do not add local cases.",
            ],
        }
    }
}

fn entries<'a>(value: &'a Value, name: &str, path: &str) -> Checked<&'a [Value]> {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("missing {name} array in {path}"))
}
fn field<'a>(value: &'a Value, name: &str, path: &str) -> Checked<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("missing {name} string in {path}"))
}

fn inventory(root: &Path) -> Checked<Inventory> {
    let mut collector = Collector::new(root);
    fixtures::collect(&mut collector)?;
    panels::collect(&mut collector)?;
    retained::collect(&mut collector)?;
    Ok(collector.finish())
}

fn markdown(report: &Inventory) -> String {
    let mut counts = BTreeMap::<&str, usize>::new();
    for row in report.artifacts.values() {
        *counts.entry(row.artifact_kind).or_default() += 1;
    }
    let mut text = String::from(
        "# Semantic evidence inventory\n\n| Artifact kind | Artifact records |\n| --- | ---: |\n",
    );
    for (kind, count) in counts {
        text.push_str(&format!("| {kind} | {count} |\n"));
    }
    text.push_str(&format!("\n{} source identities have multiple claimed truth owners. See `overlapping_truth_owners` in `inventory.json`.\n",
        report.overlapping_truth_owners.len()));
    for limitation in &report.limitations {
        text.push_str(&format!("\n- {limitation}"));
    }
    text.push('\n');
    text
}

pub(super) fn run(args: &[String]) -> Checked<()> {
    let out = match args {
        [] => PathBuf::from("target/ripr/reports/semantic-evidence-inventory"),
        [option, dir] if option == "--out" => PathBuf::from(dir),
        _ => return Err("usage: cargo xtask verdict-corpus inventory [--out DIRECTORY]".into()),
    };
    if out.as_os_str().is_empty() {
        return Err("inventory output directory must be nonempty".into());
    }
    let report = inventory(Path::new("."))?;
    let mut json = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    json.push(b'\n');
    publish::reports(&out, &json, &markdown(&report))?;
    println!(
        "Wrote {} artifact records to {}",
        report.artifacts.len(),
        out.display()
    );
    Ok(())
}
