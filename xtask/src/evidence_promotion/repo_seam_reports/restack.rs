//! Restack only the generation pins and stale captures (#16204). Case files and
//! all other corpus fields belong to the already composed working tree.
use super::super::{parse_json_rejecting_duplicate_keys, report_cache_schema as schema};
use super::*;
use std::fs;
use std::io::Write;

type Pins = BTreeMap<String, (String, String)>;
const KEY: &str = "report_cache_schema_pins";

fn pin_union(local: &Value, donor: Option<&Value>) -> Result<Pins, String> {
    let mut union = Pins::new();
    for corpus in std::iter::once(local).chain(donor) {
        let rows = corpus
            .get(KEY)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("missing or invalid {KEY} array"))?;
        let mut errors = Vec::new();
        let pins = schema::read_pins(corpus, &mut errors);
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        // read_pins trims strings and ignores additional fields. A writer
        // must never silently normalize a conflict or drop unknown metadata.
        for row in rows {
            if row.as_object().is_none_or(|fields| {
                fields.len() != 3
                    || fields
                        .values()
                        .any(|v| v.as_str().is_none_or(|s| s.trim() != s))
            }) {
                return Err(format!(
                    "{KEY}: refuse a noncanonical or extended pin {row}"
                ));
            }
        }
        for (path, pin) in pins {
            if union.get(&path).is_some_and(|old| old != &pin) {
                return Err(format!("{KEY}: conflicting version or reason for {path}"));
            }
            union.insert(path, pin);
        }
    }
    Ok(union)
}

// Preserve the original file outside this array, including inline case
// formatting. The sidecars appended by the reader never enter corpus.json.
fn replace_pins(text: &str, pins: &Pins) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Pin<'a> {
        report: &'a str,
        cache_schema_version: &'a str,
        reason: &'a str,
    }
    let rows = pins
        .iter()
        .map(|(report, (cache_schema_version, reason))| Pin {
            report,
            cache_schema_version,
            reason,
        })
        .collect::<Vec<_>>();
    let encoded = serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?;
    // Walk only the top-level object of the already validated document.
    // Use serde for boundaries even if an earlier case contains this key
    // or a string in the array contains brackets or escaped quotes.
    let mut object = text
        .trim_start()
        .strip_prefix('{')
        .ok_or("expected corpus object")?;
    loop {
        let mut keys = serde_json::Deserializer::from_str(object).into_iter::<String>();
        let key = keys
            .next()
            .ok_or("missing corpus field")?
            .map_err(|e| e.to_string())?;
        let tail = object[keys.byte_offset()..]
            .trim_start()
            .strip_prefix(':')
            .ok_or("missing corpus value")?
            .trim_start();
        let mut stream =
            serde_json::Deserializer::from_str(tail).into_iter::<serde::de::IgnoredAny>();
        stream
            .next()
            .ok_or("missing corpus value")?
            .map_err(|e| e.to_string())?;
        if key == KEY {
            let start = text.len() - tail.len();
            let mut result = text.to_owned();
            result.replace_range(
                start..start + stream.byte_offset(),
                &encoded.replace('\n', "\n  "),
            );
            return Ok(result);
        }
        object = tail[stream.byte_offset()..]
            .trim_start()
            .strip_prefix(',')
            .ok_or_else(|| format!("cannot locate {KEY}"))?;
    }
}

fn require_fixture_path(path: &str) -> Result<(), String> {
    if !path.starts_with("fixtures/")
        || path.contains(['\\', ':'])
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || Path::new(path).ancestors().any(Path::is_symlink)
    {
        return Err(format!("expected a plain repository fixture path: {path}"));
    }
    Ok(())
}

struct Target {
    path: String,
    subject: String,
    original: String,
    report: Value,
}

fn plan(corpus: &Value, pins: &Pins, current: &str) -> Result<Vec<Target>, String> {
    let cases = corpus["cases"]
        .as_array()
        .ok_or("the honesty corpus has no cases")?;
    let mut errors = Vec::new();
    let mut subjects = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for (id, path, subject) in repo_seam_cases(cases, &mut errors) {
        if matches!(id.as_str(), "" | "<missing-id>") || !ids.insert(id.clone()) {
            return Err(format!("missing or duplicate repo-seam case id: {id}"));
        }
        if subjects.get(&path).is_some_and(|other| other != &subject) {
            return Err(format!("{id}: conflicting subjects for {path}"));
        }
        subjects.insert(path, subject);
    }
    // The digest rules cover the entire inventory, including pins and
    // projections. Retain the same input bytes for the pre-write check.
    let mut reports = Vec::new();
    let mut originals = Vec::new();
    let mut targets = Vec::new();
    let dir = Path::new(EVIDENCE_PROMOTION_HONESTY_CORPUS).with_file_name("reports");
    for path in schema::report_paths(&dir)? {
        let path = normalize_path(&path);
        require_fixture_path(&path)?;
        let original = fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let report =
            parse_json_rejecting_duplicate_keys(&original).map_err(|e| format!("{path}: {e}"))?;
        if let Some(problem) = report_digest_problem(&path, &original) {
            return Err(problem);
        }
        originals.push(original);
        reports.push((path, report));
    }
    let exemptions = read_digest_exemptions(corpus, &mut errors);
    stamp_problems(&reports, &exemptions, &mut errors);
    required_digest_problems(corpus, &reports, &mut errors);
    let mut kept = Vec::new();
    for ((path, report), original) in reports.into_iter().zip(originals) {
        let subject = subjects.remove(&path);
        let version = schema::recorded_version(&report);
        if subject.is_some() && version.is_none() {
            return Err(format!("{path}: missing recorded cache schema"));
        }
        if !pins.contains_key(&path) && version.is_some_and(|v| schema::is_older(v, current)) {
            let subject =
                subject.ok_or_else(|| format!("{path}: no repo-seam case with report_subject"))?;
            require_fixture_path(&subject)?;
            require_cargo_subject(&subject)?;
            if !carries_digest(&report) {
                return Err(format!("{path}: missing content_sha256"));
            }
            targets.push(Target {
                path,
                subject,
                original,
                report,
            });
        } else {
            kept.push((path, report));
        }
    }
    if let Some(path) = subjects.keys().next() {
        return Err(format!("missing repo-seam capture: {path}"));
    }
    schema::check_reports(
        &kept,
        current,
        pins,
        &mut errors,
        None::<fn(&str) -> Result<String, String>>,
    );
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    println!(
        "generation {current}: {} pins, {} unchanged files, {} to recapture",
        pins.len(),
        kept.len(),
        targets.len()
    );
    Ok(targets)
}

// The recorded scratch root belongs to the producer's OS. Never open it or
// interpret it relative to this host. A UNC root needs both server and share.
fn legacy_absolute_root(root: &str) -> bool {
    if root.starts_with('/') {
        return true;
    }
    let path = repo_policy::normalize_slashes(root);
    let has_share = |unc: &str| {
        let mut parts = unc.split('/');
        let named = |part: Option<&str>| !matches!(part, None | Some("" | "." | ".."));
        named(parts.next()) && named(parts.next())
    };
    // Check verbatim forms before UNC so '?' cannot stand in for a server.
    if let Some(rest) = path.strip_prefix("//?/") {
        return crate::has_windows_drive_prefix(rest)
            || rest
                .split_once('/')
                .is_some_and(|(kind, unc)| kind.eq_ignore_ascii_case("UNC") && has_share(unc));
    }
    crate::has_windows_drive_prefix(&path) || path.strip_prefix("//").is_some_and(has_share)
}

fn check_fresh_capture(target: &Target, fresh: &Value, current: &str) -> Result<(), String> {
    let path = &target.path;
    if fresh["run_status"] != "complete"
        || fresh["scope"] != "repo"
        || schema::recorded_version(fresh) != Some(current)
        || !matches!(schema::producer_commit(fresh), Some((_, false)))
    {
        return Err(format!(
            "{path}: expected a complete repo capture from a clean producer at cache schema {current}"
        ));
    }
    // Only the generation changes in the subject. The portable input identity
    // also binds the manifest and analysis configuration, unlike the file list.
    let old = &target.report;
    // Legacy captures still have absolute scratch roots. When a portable
    // path is present it must name this precise subject as well.
    let root = old
        .pointer("/artifact/repository/root")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut expected = old["source_subject"].clone();
    expected["corpus"]["cache_schema_version"] = current.into();
    let identity = "/artifact/analysis/input_identity";
    if (root != target.subject && !legacy_absolute_root(root))
        || expected != fresh["source_subject"]
        || old.pointer(identity).and_then(Value::as_str).is_none()
        || old.pointer(identity) != fresh.pointer(identity)
    {
        return Err(format!(
            "{path}: stale or wrong report_subject {}",
            target.subject
        ));
    }
    let errors = compare_judged_seams(path, old, fresh, true);
    if !errors.is_empty() {
        return Err(format!(
            "{}\nreview the analyzer change before a single-case recapture",
            errors.join("\n")
        ));
    }
    Ok(())
}

struct Edit {
    path: String,
    original: String,
    next: String,
}

fn publish(edits: &[Edit], inputs: &[(String, SubjectFiles)]) -> Result<(), String> {
    for (subject, files) in inputs {
        require_fixture_path(subject)?;
        if &subject_files(Path::new(subject), None)? != files {
            return Err(format!(
                "{subject} changed during recapture, rerun the restack"
            ));
        }
    }
    for edit in edits {
        require_fixture_path(&edit.path)?;
        if fs::read(&edit.path).map_err(|e| format!("{}: {e}", edit.path))?
            != edit.original.as_bytes()
        {
            return Err(format!(
                "{} changed during recapture, rerun the restack",
                edit.path
            ));
        }
    }
    // Replace a complete file at a time. A publication I/O failure can
    // leave a prefix applied. Rerunning skips those current captures.
    for edit in edits {
        let path = &edit.path;
        let temp = format!("{path}.restack-{}", std::process::id());
        let mut file = fs::File::create_new(&temp).map_err(|e| format!("{temp}: {e}"))?;
        let written = file.write_all(edit.next.as_bytes());
        drop(file);
        if let Err(e) = written.and_then(|()| fs::rename(&temp, path)) {
            let _ = fs::remove_file(&temp);
            return Err(format!("failed to replace {path}: {e}"));
        }
        println!("updated {path}");
    }
    Ok(())
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let (args, write) = match args {
        [rest @ .., flag] if flag == "--write" => (rest, true),
        _ => (args, false),
    };
    let donor = match args {
        [] => None,
        [flag, path] if flag == "--pins-from" && !path.starts_with("--") => {
            let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            Some(parse_json_rejecting_duplicate_keys(&text).map_err(|e| format!("{path}: {e}"))?)
        }
        _ => return Err(USAGE.into()),
    };
    let path = EVIDENCE_PROMOTION_HONESTY_CORPUS;
    require_fixture_path(path)?;
    let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let corpus = read_evidence_promotion_corpus(Path::new(path))?;
    let pins = pin_union(&corpus, donor.as_ref())?;
    let updated = replace_pins(&text, &pins)?;
    let current = schema::current_generation()?;
    let targets = plan(&corpus, &pins, &current)?;
    let mut edits = Vec::new();
    let mut inputs = Vec::new();
    if !targets.is_empty() {
        let binary = build_producer()?;
        for target in targets {
            println!("checking {} from {}", target.path, target.subject);
            let (next, files) = capture(&target.path, Path::new(&target.subject), &binary)?;
            let fresh = parse_json_rejecting_duplicate_keys(&next)?;
            check_fresh_capture(&target, &fresh, &current)?;
            inputs.push((target.subject, files));
            edits.push(Edit {
                path: target.path,
                original: target.original,
                next,
            });
        }
    }
    if text != updated {
        println!("pin array changes in {path}");
        edits.push(Edit {
            path: path.into(),
            original: text,
            next: updated,
        });
    }
    if write {
        if !edits.is_empty() && read_evidence_promotion_corpus(Path::new(path))? != corpus {
            return Err("corpus changed during recapture, rerun the restack".into());
        }
        publish(&edits, &inputs)?;
    } else {
        println!(
            "dry run: {} files would change, pass --write to apply",
            edits.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
