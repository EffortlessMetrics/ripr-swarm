use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub schema: u32,
    pub plan_sha256: String,
    pub left: Selection,
    pub right: Selection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub label: String,
    receipt_sha256: String,
    head: String,
    tree: String,
    changes_sha256: String,
}

#[derive(Deserialize)]
pub(super) struct Plan {
    schema: u32,
    plan: Vec<(String, Vec<String>)>,
    host: Value,
    rustc: String,
    cargo: String,
    lock: String,
    root: String,
    target: String,
    cargo_config: String,
    env: BTreeMap<String, String>,
    initial_target: String,
}

#[derive(Deserialize)]
struct Receipt {
    label: String,
    context: String,
    before: Value,
    after: Value,
    argv: Vec<String>,
    status: i32,
    guard: Option<String>,
    wall: f64,
    user: Option<f64>,
    system: Option<f64>,
    waited_maxrss_kib: Option<i64>,
    target_allocated_bytes: Option<i64>,
    stdout_sha256: String,
    timings_html_sha256: Option<String>,
}

pub(super) struct Sample {
    pub label: String,
    pub source: Value,
    pub argv: Vec<String>,
    pub units: BTreeMap<String, (bool, Value)>,
    pub wall: f64,
    pub user: Option<f64>,
    pub system: Option<f64>,
    pub rss: Option<i64>,
    pub disk: Option<i64>,
    pub timings: Option<String>,
}

pub(super) fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > limit {
        return Err("expected a bounded regular file".into());
    }
    let mut data = Vec::new();
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err("read exceeds bound".into());
    }
    Ok(data)
}

fn hex_id(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn verified(path: &Path, digest: &str, limit: u64) -> Result<Vec<u8>, String> {
    let bytes = bounded(path, limit)?;
    if !hex_id(digest, 64) || format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(format!("digest mismatch for {}", path.display()));
    }
    Ok(bytes)
}

pub(super) fn plan(root: &Path, digest: &str) -> Result<Plan, String> {
    let plan: Plan =
        serde_json::from_slice(&verified(&root.join("plan.json"), digest, 256 * 1024)?)
            .map_err(|e| e.to_string())?;
    if plan.schema != 1
        || !(plan.host.is_object() || plan.host.as_str().is_some_and(|s| !s.is_empty()))
        || !plan.rustc.lines().any(|l| l.starts_with("host: "))
        || !plan.cargo.lines().any(|l| l.starts_with("host: "))
        || plan.rustc.is_empty()
        || plan.cargo.is_empty()
        || !hex_id(&plan.lock, 64)
        || !hex_id(&plan.cargo_config, 64)
        || !plan.root.starts_with('/')
        || format!("{}/target", plan.root.trim_end_matches('/')) != plan.target
        || !plan.env.contains_key("CARGO_INCREMENTAL")
        || !plan.env.contains_key("CARGO_BUILD_JOBS")
        || !matches!(plan.initial_target.as_str(), "absent" | "absent_or_empty")
        || plan.plan.is_empty()
    {
        return Err("missing experiment context".into());
    }
    Ok(plan)
}

fn units(
    raw: &[u8],
    allows_program_output: bool,
) -> Result<BTreeMap<String, (bool, Value)>, String> {
    let mut all = BTreeMap::new();
    let mut finished = false;
    for line in raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        if finished && allows_program_output {
            if serde_json::from_slice::<Value>(line)
                .ok()
                .and_then(|v| v.get("reason").cloned())
                .is_some()
            {
                return Err("Cargo records after terminal".into());
            }
            continue;
        }
        if finished {
            return Err("output after build terminal".into());
        }
        let row: Value =
            serde_json::from_slice(line).map_err(|e| format!("invalid Cargo record: {e}"))?;
        match row["reason"].as_str() {
            Some("build-finished") if row["success"] == true => finished = true,
            Some("compiler-artifact") => {
                let target = &row["target"];
                if row["package_id"].as_str().is_none_or(str::is_empty)
                    || target["name"].as_str().is_none_or(str::is_empty)
                    || [&target["kind"], &target["crate_types"], &row["filenames"]]
                        .iter()
                        .any(|v| {
                            v.as_array().is_none_or(|a| {
                                a.is_empty()
                                    || !a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))
                            })
                        })
                    || target["edition"].as_str().is_none_or(str::is_empty)
                    || target["src_path"]
                        .as_str()
                        .is_none_or(|s| !s.starts_with('/'))
                    || row["profile"]["opt_level"]
                        .as_str()
                        .is_none_or(str::is_empty)
                    || row["profile"].get("debuginfo").is_none()
                    || ["test", "debug_assertions", "overflow_checks"]
                        .iter()
                        .any(|k| row["profile"][k].as_bool().is_none())
                    || row["features"]
                        .as_array()
                        .is_none_or(|a| !a.iter().all(Value::is_string))
                    || row
                        .get("executable")
                        .is_none_or(|v| !(v.is_null() || v.is_string()))
                {
                    return Err("incomplete Cargo artifact identity".into());
                }
                let fresh = row["fresh"].as_bool().ok_or("missing native freshness")?;
                let id = json!({"package_id":row["package_id"],"target":target,"profile":row["profile"],"features":row["features"],"filenames":row["filenames"],"executable":row["executable"]});
                if all.insert(id.to_string(), (fresh, id)).is_some() {
                    return Err("ambiguous duplicate artifact identity".into());
                }
            }
            Some("compiler-message" | "build-script-executed") => (),
            _ => return Err("unexpected Cargo row or unsuccessful terminal".into()),
        }
    }
    if !finished || all.is_empty() {
        return Err("missing terminal success or empty native inventory".into());
    }
    Ok(all)
}

pub(super) fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 80
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn read_sample(
    root: &Path,
    plan: &Plan,
    context: &str,
    expected: Selection,
) -> Result<Sample, String> {
    let label = &expected.label;
    if !valid_label(label) {
        return Err("invalid sample label".into());
    }
    let commands: Vec<_> = plan.plan.iter().filter(|(name, _)| name == label).collect();
    let [(_, argv)] = commands.as_slice() else {
        return Err("sample missing or ambiguous in plan".into());
    };
    let r: Receipt = serde_json::from_slice(&verified(
        &root.join(format!("{label}.json")),
        &expected.receipt_sha256,
        1024 * 1024,
    )?)
    .map_err(|e| e.to_string())?;
    if &r.label != label
        || r.context != context
        || &r.argv != argv
        || r.status != 0
        || r.guard.is_some()
    {
        return Err("failed, stale or different invocation".into());
    }
    if r.before != r.after
        || !hex_id(&expected.head, 40)
        || !hex_id(&expected.tree, 40)
        || !hex_id(&expected.changes_sha256, 64)
        || r.before["head"] != expected.head
        || r.before["tree"] != expected.tree
        || r.before["changes_sha256"] != expected.changes_sha256
    {
        return Err("changed or unexpected source".into());
    }
    if r.argv.first().map(String::as_str) != Some("cargo")
        || !matches!(
            r.argv.get(1).map(String::as_str),
            Some("build" | "run" | "test")
        )
        || ![Some(r.wall), r.user, r.system]
            .into_iter()
            .flatten()
            .all(|n| n.is_finite() && n >= 0.0)
        || r.waited_maxrss_kib.is_some_and(|v| v <= 0)
        || r.target_allocated_bytes.is_some_and(|v| v < 0)
    {
        return Err("invalid Cargo measurement".into());
    }
    let raw = verified(
        &root.join(format!("{label}.stdout")),
        &r.stdout_sha256,
        32 * 1024 * 1024,
    )?;
    let units = units(&raw, r.argv[1] != "build")?;
    if r.argv[1] == "test" && r.argv.last().is_some_and(|s| s == "--exact") {
        let name = r
            .argv
            .get(r.argv.len() - 2)
            .ok_or("missing test selector")?;
        let expected = format!("test {name} ... ok");
        let stdout = std::str::from_utf8(&raw).map_err(|e| e.to_string())?;
        if !stdout.lines().any(|line| line == expected)
            || !stdout
                .lines()
                .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
        {
            return Err("selected exact test did not execute and pass".into());
        }
    }
    if label == "cold" && (plan.plan[0].0 != *label || units.values().any(|(fresh, _)| *fresh)) {
        return Err("invalid empty-target control".into());
    }
    Ok(Sample {
        label: r.label,
        source: r.before,
        argv: r.argv,
        units,
        wall: r.wall,
        user: r.user,
        system: r.system,
        rss: r.waited_maxrss_kib,
        disk: r.target_allocated_bytes,
        timings: r.timings_html_sha256.filter(|digest| {
            verified(
                &root.join(format!("{label}.html")),
                digest,
                16 * 1024 * 1024,
            )
            .is_ok()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The native fixture and protected phase reporter also exercise real Cargo.
    // These records isolate the decoder from digest and command-status rejection.
    fn artifact(fresh: bool) -> Value {
        json!({
            "reason":"compiler-artifact","package_id":"path+file:///src/p#1.0.0",
            "target":{"name":"p","kind":["lib"],"crate_types":["lib"],"edition":"2021","src_path":"/src/p/lib.rs"},
            "profile":{"test":false,"opt_level":"0","debuginfo":0,"debug_assertions":true,"overflow_checks":true},
            "features":[],"filenames":["/src/target/debug/libp.rlib"],"executable":null,"fresh":fresh
        })
    }
    fn stream(rows: &[Value]) -> Vec<u8> {
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }
    /// The refusal text of a stream that must not count, or an error naming
    /// how many units it was wrongly accepted with.
    fn refused(raw: &[u8], allows_program_output: bool) -> Result<String, String> {
        match units(raw, allows_program_output) {
            Ok(accepted) => Err(format!(
                "stream was accepted with {} unit(s): {}",
                accepted.len(),
                String::from_utf8_lossy(raw)
            )),
            Err(refusal) => Ok(refusal),
        }
    }
    #[test]
    fn fresh_and_rebuilt_share_unit_identity_but_not_observed_work() -> Result<(), String> {
        let end = json!({"reason":"build-finished","success":true});
        let warm = units(&stream(&[artifact(true), end.clone()]), false)?;
        let edited = units(&stream(&[artifact(false), end.clone()]), false)?;
        assert!(warm.keys().eq(edited.keys()));
        assert_eq!(warm.values().map(|u| u.0).collect::<Vec<_>>(), [true]);
        assert_eq!(edited.values().map(|u| u.0).collect::<Vec<_>>(), [false]);
        // Features are part of the artifact key even when name and path match.
        let mut other = artifact(true);
        other["features"] = json!(["extra"]);
        assert!(units(&stream(&[other, end]), false)?.keys().ne(warm.keys()));
        Ok(())
    }
    #[test]
    fn incomplete_failed_duplicate_and_trailing_streams_do_not_count() -> Result<(), String> {
        let end = json!({"reason":"build-finished","success":true});
        let fail = json!({"reason":"build-finished","success":false});
        let row = artifact(true);
        let mut partial = row.clone();
        partial["profile"]
            .as_object_mut()
            .ok_or("fixture profile must be an object")?
            .remove("opt_level");
        for rows in [
            vec![end.clone()],
            vec![row.clone()],
            vec![row.clone(), fail],
            vec![row.clone(), row.clone(), end.clone()],
            vec![partial, end.clone()],
            vec![row.clone(), end.clone(), end.clone()],
        ] {
            refused(&stream(&rows), false)?;
        }
        let mut mixed = stream(&[row.clone(), end.clone()]);
        mixed.extend_from_slice(b"\ntest result: ok\n");
        assert_eq!(units(&mixed, true)?.len(), 1);
        refused(&mixed, false)?;
        refused(&stream(&[row.clone(), end, row]), true)?;
        refused(b"{", false)?;
        Ok(())
    }
}
