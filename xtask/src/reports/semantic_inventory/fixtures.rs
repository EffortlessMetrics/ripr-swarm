use super::{Artifact, Checked, Collector, Disposition, UNKNOWN, entries, field};
use crate::evidence_promotion::{
    EVIDENCE_PROMOTION_HONESTY_CORPUS, read_evidence_promotion_corpus,
};
use crate::reports::{fixtures::is_manifest_only_fixture_dir, verdict_corpus};

const DOMOCK_FIXTURE: &str = "fixtures/ts_domock_relation_gate";
const DOMOCK_APPROXIMATION: &str = "#4154: doMock registration conservatively withholds real owner-call credit; invocation order is unresolved.";

pub(super) fn collect(c: &mut Collector<'_>) -> Checked<()> {
    for language in ["rust", "python", "typescript", "perl"] {
        c.require(&format!("fixtures/{language}-verdict-corpus/corpus.json"))?;
    }
    c.require(&format!("{DOMOCK_FIXTURE}/SPEC.md"))?;
    for path in c.children("fixtures")? {
        let absolute = c.require(&path)?;
        if !absolute.is_dir() {
            continue;
        }
        let manifest_only = is_manifest_only_fixture_dir(&absolute);
        // Check every present component, including broken links in orphans.
        c.children(&path)?;
        let expected = absolute.join("expected").is_dir();
        let input = absolute.join("input").is_dir();
        let diff = absolute.join("diff.patch").is_file();
        let family = fixture_family(&path, &absolute);
        let (kind, class, disposition) = match (manifest_only, input, diff, expected) {
            (true, _, _, _) => (
                "fixture_manifest",
                "fixture_family",
                Disposition::RequiresIndependentJudgment,
            ),
            (false, true, true, true) => (
                "executable_fixture",
                "fixture_input",
                Disposition::RequiresIndependentJudgment,
            ),
            _ => (
                "orphan_fixture",
                "incomplete_fixture",
                Disposition::RequiresIndependentJudgment,
            ),
        };
        let language = if kind == "executable_fixture"
            && matches!(family, "typescript" | "javascript" | UNKNOWN)
        {
            let patch = format!("{path}/diff.patch");
            let text = std::fs::read_to_string(c.require(&patch)?)
                .map_err(|e| format!("read {patch}: {e}"))?;
            script_language(&text)
        } else {
            family
        };
        let mut row = Artifact::new(&path, "", &path, language, kind, class, disposition);
        if path == DOMOCK_FIXTURE {
            row.approximation_or_defect = Some(DOMOCK_APPROXIMATION.into());
            row.concept_families
                .push("mocked owner and module load order".into());
        }
        c.add(row)?;
        if expected {
            goldens(c, &path, &format!("{path}/expected"), language)?;
        }
        if let Some(language) = path
            .strip_prefix("fixtures/")
            .and_then(|s| s.strip_suffix("-verdict-corpus"))
        {
            verdict(c, &path, language)?;
        }
    }
    promotion(c)
}

fn goldens(c: &mut Collector<'_>, family: &str, dir: &str, language: &str) -> Checked<()> {
    for file in c.children(dir)? {
        if c.require(&file)?.is_dir() {
            goldens(c, family, &file, language)?;
            continue;
        }
        let case_file;
        let source = if family.ends_with("-verdict-corpus") && dir.ends_with("/expected/rows") {
            let id = file
                .rsplit('/')
                .next()
                .and_then(|s| s.strip_suffix(".json"))
                .ok_or_else(|| format!("unexpected verdict golden: {file}"))?;
            case_file = format!("{family}/cases/{id}.json");
            c.require(&case_file)?;
            &case_file
        } else {
            family
        };
        let mut row = Artifact::new(
            &file,
            "",
            source,
            language,
            "golden_output",
            "output_contract",
            Disposition::RetainAsOutputContractOnly,
        );
        row.product_output_authority = "Repository golden for the fixture's expected output".into();
        c.add(row)?;
    }
    Ok(())
}

// JS and TS share one adapter. Only the changed files identify its language.
// A mixed patch needs per-owner adjudication before it can enter either profile.
pub(super) fn script_language(patch: &str) -> &'static str {
    // The parser drops a git section with no `---`/`+++` lines (mode change,
    // empty file), so its file would go unread.
    let mut unread = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            if unread {
                return UNKNOWN;
            }
            unread = true;
        } else if line.starts_with("--- ") {
            unread = false;
        }
    }
    if unread {
        return UNKNOWN;
    }
    let Ok(diff) = crate::python_judged_panel::parse_unified_diff(patch) else {
        return UNKNOWN;
    };
    let mut language = None;
    for section in diff.sections {
        // A hunk of context lines alone edits nothing.
        let edits = section
            .hunks
            .iter()
            .any(|hunk| !hunk.added.is_empty() || !hunk.deleted.is_empty());
        if !edits || (section.old_path.is_some() && section.old_path != section.new_path) {
            return UNKNOWN;
        }
        let Some(current @ ("javascript" | "typescript")) = section
            .new_path
            .as_deref()
            .and_then(verdict_corpus::expected_language)
        else {
            return UNKNOWN;
        };
        if language
            .replace(current)
            .is_some_and(|first| first != current)
        {
            return UNKNOWN;
        }
    }
    language.unwrap_or(UNKNOWN)
}

fn fixture_family(path: &str, dir: &std::path::Path) -> &'static str {
    let name = path.trim_start_matches("fixtures/");
    for (prefixes, language) in [
        (&["typescript", "ts_"][..], "typescript"),
        (&["javascript", "js_"], "javascript"),
        (&["python", "pytest", "py_"], "python"),
        (&["perl"], "perl"),
        (&["rust", "cargo_"], "rust"),
        (&["bun"], "typescript/bun/rust"),
        (&["dotnet"], "dotnet"),
    ] {
        if prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            return language;
        }
    }
    if dir.join("input/Cargo.toml").is_file() {
        "rust"
    } else if dir.join("input/pyproject.toml").is_file() {
        "python"
    } else {
        "unknown"
    }
}

pub(super) fn promotion(c: &mut Collector<'_>) -> Checked<()> {
    let file = EVIDENCE_PROMOTION_HONESTY_CORPUS;
    let path = c.require(file)?;
    let mut split = std::collections::BTreeMap::new();
    for path in c.children_if_present("fixtures/evidence-promotion-honesty-corpus/cases")? {
        if path.ends_with(".json") {
            let doc = c.json(&path)?;
            let id = field(&doc, "id", &path)?;
            if split.insert(id.to_owned(), path).is_some() {
                return Err(format!("duplicate evidence-promotion id {id}"));
            }
        }
    }
    let doc = read_evidence_promotion_corpus(&path)?;
    for case in entries(&doc, "cases", file)? {
        let id = field(case, "id", file)?;
        let owner = split.get(id).map(String::as_str).unwrap_or(file);
        let language = field(case, "language", owner)?;
        let mut source = format!("{owner}#{id}");
        for key in [
            "source_report",
            "report_subject",
            "source_fixture",
            "external_patch",
        ] {
            if let Some(reference) = case[key].as_str() {
                c.require(reference)?;
                source = reference.strip_suffix("/input").unwrap_or(reference).into();
            }
        }
        let mut row = Artifact::new(
            owner,
            id,
            &source,
            language,
            "evidence_promotion_control",
            "promotion_expectation",
            Disposition::RetainAsOutputContractOnly,
        );
        row.product_output_authority =
            format!("{} control assertions", field(case, "tier", owner)?);
        row.concept_families
            .push(field(case, "vector", owner)?.into());
        if source == DOMOCK_FIXTURE {
            row.approximation_or_defect = Some(DOMOCK_APPROXIMATION.into());
        }
        if let Some(path) = case["source_report"].as_str() {
            row.provenance = path.into();
        }
        if let Some(commit) = case["external_commit"].as_str() {
            row.provenance = format!("pinned external subject {commit}");
        }
        c.add(row)?;
    }
    Ok(())
}

fn verdict(c: &mut Collector<'_>, path: &str, language: &str) -> Checked<()> {
    // The same loader as the checker validates retained excerpts, diff paths,
    // truth, provenance, spec targets, and the accepted false/missed-credit ledger.
    c.check_tree(path)?;
    let dir = c.require(path)?;
    let (corpus, _) = verdict_corpus::validated_corpus(&dir)?;
    for subject in corpus.subjects {
        let file = format!("{path}/subjects/{}.json", subject.subject_id);
        let mut row = Artifact::new(
            &file,
            "",
            &file,
            language,
            "retained_subject",
            subject.origin.as_str(),
            Disposition::ReuseDirectly,
        );
        row.provenance = match (subject.upstream, subject.commit) {
            (Some(repo), Some(commit)) => format!("{repo}@{commit}"),
            _ => format!("{}: {}", subject.origin.as_str(), subject.version_label),
        };
        c.add(row)?;
    }
    for case in corpus.cases {
        let file = format!("{path}/cases/{}.json", case.case_id);
        let mut judgment = Artifact::new(
            &file,
            "truth",
            &file,
            language,
            "verdict_label",
            "verdict_case",
            Disposition::AdaptAsLanguagePack,
        );
        judgment.truth_authority = format!(
            "{}: {}",
            case.truth.method,
            serde_json::to_value(case.truth.state).map_err(|e| e.to_string())?
        );
        judgment.concept_families = vec![case.behavior_family, case.test_shape];
        judgment.provenance = format!("{path}/subjects/{}.json", case.subject_id);
        c.add(judgment)?;
        let mut runtime = Artifact::new(
            &file,
            "truth/mutants",
            &file,
            language,
            "verdict_runtime_witness",
            "retained_run",
            Disposition::RetainAsLinkedRuntimeEvidence,
        );
        runtime.runtime_evidence_authority =
            format!("{} ({})", case.truth.test_command, case.truth.toolchain);
        c.add(runtime)?;
        let mut observation = Artifact::new(
            &file,
            "labeling_observation",
            &file,
            language,
            "labeling_observation",
            "historical_product_output",
            Disposition::RetainAsOutputContractOnly,
        );
        observation.product_output_authority =
            "Retained full-checkout verdict and excerpt parity".into();
        observation.provenance = case.labeling_observation.ripr_commit;
        c.add(observation)?;
        if let Some(packet) = case.perl_facts {
            let mut row = Artifact::new(
                &format!("{path}/{}", packet.packet),
                &case.case_id,
                &file,
                "perl",
                "fact_packet",
                "producer_input",
                Disposition::ReuseDirectly,
            );
            row.provenance = format!("{} {}", packet.provenance.as_str(), packet.sha256);
            c.add(row)?;
        }
    }
    for accepted in verdict_corpus::known_false::load_entries(&dir)? {
        let subject = format!("{path}/cases/{}.json", accepted.case);
        let mut row = Artifact::new(
            &format!("{path}/known-false/{}.toml", accepted.case),
            "",
            &subject,
            language,
            "known_false_allowance",
            "known_defect",
            Disposition::RequiresIndependentJudgment,
        );
        row.approximation_or_defect = Some(format!("#{}: {}", accepted.issue, accepted.reason));
        c.add(row)?;
    }
    for accepted in verdict_corpus::known_false::load_missed_credit_entries(&dir)? {
        let subject = format!("{path}/cases/{}.json", accepted.case);
        let mut row = Artifact::new(
            &format!("{path}/missed-credit.toml"),
            &accepted.case,
            &subject,
            language,
            "missed_credit_allowance",
            "accepted_limitation",
            Disposition::RequiresIndependentJudgment,
        );
        row.approximation_or_defect = Some(accepted.reason);
        c.add(row)?;
    }
    Ok(())
}
