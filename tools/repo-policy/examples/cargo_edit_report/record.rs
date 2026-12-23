//! Local Linux producer. The caller owns an isolated worktree, its target, and the run directory.
use super::input::{bounded, valid_label};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

type R<T> = Result<T, String>;
fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn write_new(path: &Path, data: &[u8]) -> R<()> {
    File::create_new(path)
        .and_then(|mut f| f.write_all(data))
        .map_err(|e| format!("{}: {e}", path.display()))
}
fn json_bytes(value: &Value) -> R<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|e| e.to_string())
}
fn output(program: &str, args: &[&str], vars: &BTreeMap<String, String>) -> R<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .envs(vars)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let pipe = child.stdout.take().ok_or("missing observation pipe")?;
    let read = pipe.take(32 * 1024 * 1024 + 1).read_to_end(&mut bytes);
    let status = child.wait().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if !status.success() || bytes.len() > 32 * 1024 * 1024 {
        return Err(format!(
            "failed or oversized observation: {program} {args:?} ({status})"
        ));
    }
    Ok(bytes)
}
fn string(program: &str, args: &[&str], vars: &BTreeMap<String, String>) -> R<String> {
    String::from_utf8(output(program, args, vars)?)
        .map(|s| s.trim().to_owned())
        .map_err(|e| e.to_string())
}
fn environment() -> R<BTreeMap<String, String>> {
    for key in [
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
        "CARGO_BUILD_TARGET",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    ] {
        if env::var_os(key).is_some_and(|v| !v.is_empty()) {
            return Err(format!("unsupported ambient Cargo override: {key}"));
        }
    }
    let mut vars: BTreeMap<_, _> = [
        "PATH",
        "HOME",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "RUSTUP_TOOLCHAIN",
        "RUSTC",
        "CARGO_PROFILE_DEV_DEBUG",
        "CARGO_PROFILE_TEST_DEBUG",
    ]
    .iter()
    .filter_map(|k| env::var(k).ok().map(|v| (k.to_string(), v)))
    .collect();
    vars.insert("CARGO_BUILD_JOBS".into(), "1".into());
    vars.insert("CARGO_INCREMENTAL".into(), "0".into());
    Ok(vars)
}
fn source(vars: &BTreeMap<String, String>) -> R<Value> {
    if !output(
        "git",
        &["ls-files", "--others", "--exclude-standard", "-z"],
        vars,
    )?
    .is_empty()
    {
        return Err("untracked worktree inputs".into());
    }
    let diff = output(
        "git",
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "HEAD",
            "--",
        ],
        vars,
    )?;
    Ok(json!({
        "head": string("git",&["rev-parse","HEAD"],vars)?,
        "tree": string("git",&["rev-parse","HEAD^{tree}"],vars)?,
        "changes_sha256": sha(&diff),
        "paths": string("git",&["diff","--name-only","HEAD"],vars)?.lines().collect::<Vec<_>>()
    }))
}
fn context(vars: &BTreeMap<String, String>) -> R<Value> {
    if !cfg!(target_os = "linux") {
        return Err("the local producer requires Linux".into());
    }
    let cwd = env::current_dir()
        .and_then(fs::canonicalize)
        .map_err(|e| e.to_string())?;
    if Path::new(&string("git", &["rev-parse", "--show-toplevel"], vars)?) != cwd {
        return Err("run from the worktree root".into());
    }
    let home = vars.get("HOME").ok_or("missing HOME")?;
    let cargo_home = vars
        .get("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(home).join(".cargo"));
    let config_path = cwd.join(".cargo/config.toml");
    let mut config = Vec::new();
    for dir in cwd
        .ancestors()
        .map(|d| d.join(".cargo"))
        .chain([cargo_home])
    {
        for name in ["config", "config.toml"] {
            let p = dir.join(name);
            match p.try_exists() {
                Ok(false) => continue,
                Ok(true) if p == config_path => (),
                Ok(true) => return Err(format!("unsupported inherited config {}", p.display())),
                Err(e) => return Err(e.to_string()),
            }
            config = bounded(&p, 1024 * 1024)?;
            // The supported repository config has aliases, Windows-only target flags and its three temp variables.
            let doc = std::str::from_utf8(&config)
                .map_err(|e| e.to_string())?
                .parse::<toml::Table>()
                .map_err(|e| e.to_string())?;
            for (key, value) in doc {
                match key.as_str() {
                    "alias" => (),
                    "target"
                        if value
                            .as_table()
                            .is_some_and(|t| t.keys().all(|k| k == "x86_64-pc-windows-msvc")) => {}
                    "env"
                        if value.as_table().is_some_and(|t| {
                            t.keys()
                                .all(|k| matches!(k.as_str(), "TMP" | "TEMP" | "TMPDIR"))
                        }) => {}
                    _ => return Err(format!("unsupported Cargo configuration: {key}")),
                }
            }
        }
    }
    let metadata: Value = serde_json::from_slice(&output(
        "cargo",
        &[
            "metadata",
            "--offline",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
        ],
        vars,
    )?)
    .map_err(|e| e.to_string())?;
    let target = cwd.join("target");
    if metadata["target_directory"] != json!(target) || metadata["build_directory"] != json!(target)
    {
        return Err("unsupported target or intermediate directory".into());
    }
    let mut manifests = BTreeMap::new();
    for p in std::iter::once(cwd.join("Cargo.toml")).chain(
        metadata["packages"]
            .as_array()
            .ok_or("missing workspace packages")?
            .iter()
            .map(|p| {
                p["manifest_path"]
                    .as_str()
                    .map(PathBuf::from)
                    .ok_or("missing manifest")
            })
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        let relative = p
            .strip_prefix(&cwd)
            .map_err(|e| format!("workspace manifest outside worktree: {e}"))?;
        manifests.insert(relative.to_path_buf(), sha(&bounded(&p, 4 * 1024 * 1024)?));
    }
    let rustc = vars.get("RUSTC").map_or("rustc", String::as_str);
    Ok(json!({
        "schema": 1,
        "root": cwd,
        "target": target,
        "host": string("uname", &["-srmn"], vars)?,
        "rustc": string(rustc, &["-vV"], vars)?,
        "cargo": string("cargo", &["-Vv"], vars)?,
        "lock": sha(&bounded(&cwd.join("Cargo.lock"),16*1024*1024)?),
        "cargo_config": sha(&config),
        "manifests": manifests,
        "build_directory": metadata["build_directory"],
        "env": vars,
        "cc": string("cc",&["--version"],vars)?,
        "ld": string("ld",&["--version"],vars)?
    }))
}
type Slots = Vec<(String, Vec<String>)>;
fn check_slots(slots: &Slots) -> R<()> {
    if slots.is_empty() || slots.len() > 40 || slots[0].0 != "cold" {
        return Err("start with cold, maximum 40 samples".into());
    }
    for (i, (label, argv)) in slots.iter().enumerate() {
        if !valid_label(label) || slots[..i].iter().any(|(n, _)| n == label) {
            return Err("invalid or repeated sample label".into());
        }
        // Only build the requested native library or binary, in the fixed locked default profile.
        if !valid_command(argv) {
            return Err("unsupported native Cargo selection".into());
        }
    }
    Ok(())
}
fn valid_command(argv: &[String]) -> bool {
    let fixed = [
        "--offline",
        "--locked",
        "-j",
        "1",
        "--timings",
        "--message-format=json",
        "-p",
    ];
    if argv.len() < 11
        || argv[0] != "cargo"
        || !argv[2..9].iter().map(String::as_str).eq(fixed)
        || !valid_label(&argv[9])
    {
        return false;
    }
    match argv[1].as_str() {
        "run" => {
            return argv[9] == "repo-policy"
                && matches!(&argv[10..], [sep,cmd] if sep=="--" && matches!(cmd.as_str(),"check-agent-skills"|"preflight"));
        }
        "test" => {
            return matches!(&argv[10..], [lib,sep,name,exact] if lib=="--lib" && sep=="--" && exact=="--exact" && !name.is_empty() && name.split("::").all(valid_label));
        }
        "build" => (),
        _ => return false,
    }
    let options = match &argv[10..] {
        [kind, tail @ ..] if kind == "--lib" => tail,
        [kind, bin, tail @ ..] if kind == "--bin" && valid_label(bin) => tail,
        _ => return false,
    };
    (options.is_empty() || options == ["--no-default-features"])
        || matches!(options,[flag,name] if (flag=="--features" || flag=="--profile") && valid_label(name))
}
pub(super) fn init(dir: &Path, slots_path: &Path) -> R<Value> {
    let vars = environment()?;
    let mut plan = context(&vars)?;
    let base = source(&vars)?;
    if base["changes_sha256"] != sha(b"") {
        return Err("start with a clean worktree".into());
    }
    let slots: Slots =
        serde_json::from_slice(&bounded(slots_path, 64 * 1024)?).map_err(|e| e.to_string())?;
    check_slots(&slots)?;
    if !empty_target()? {
        return Err("target already populated".into());
    }
    let parent = dir
        .parent()
        .ok_or("expected an absolute external run directory")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !dir.is_absolute() || parent.starts_with(env::current_dir().map_err(|e| e.to_string())?) {
        return Err("keep captures outside the worktree".into());
    }
    let mut nonce = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut nonce))
        .map_err(|e| e.to_string())?;
    plan["run_id"] = json!(sha(&nonce));
    plan["base"] = base;
    plan["plan"] = json!(slots);
    plan["initial_target"] = json!("absent_or_empty");
    plan["producer"] = json!("cargo_edit_report.v1");
    fs::create_dir(dir).map_err(|e| e.to_string())?;
    let bytes = json_bytes(&plan)?;
    write_new(&dir.join("plan.json"), &bytes)?;
    Ok(json!({"plan_sha256":sha(&bytes)}))
}
fn empty_target() -> R<bool> {
    match fs::symlink_metadata("target") {
        Ok(m) if m.is_dir() => fs::read_dir("target")
            .map(|mut d| d.next().is_none())
            .map_err(|e| e.to_string()),
        Ok(_) => Err("target is not an owned directory".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.to_string()),
    }
}
// Timing HTML is optional and opaque. Only retain a single file newly created
// in this invocation's owned target. A leftover "latest" link is ambiguous.
fn timing_files(directory: &Path) -> Option<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(files),
        Err(_) => return None,
    };
    for (i, entry) in entries.enumerate() {
        if i >= 1024 {
            return None;
        }
        let path = entry.ok()?.path();
        if path.file_name()?.to_str()?.starts_with("cargo-timing-")
            && path.extension().is_some_and(|ext| ext == "html")
        {
            files.insert(path);
        }
    }
    Some(files)
}
fn retain_timing(
    directory: &Path,
    before: Option<BTreeSet<PathBuf>>,
    dest: &Path,
) -> Option<String> {
    let before = before?;
    let after = timing_files(directory)?;
    let mut created = after.difference(&before);
    let current = created.next()?;
    if created.next().is_some() {
        return None;
    }
    let bytes = bounded(current, 16 * 1024 * 1024).ok()?;
    if bytes.is_empty() {
        return None;
    }
    write_new(dest, &bytes).ok()?;
    Some(sha(&bytes))
}
pub(super) fn record(dir: &Path, label: &str, expected_plan: &str) -> R<Value> {
    let vars = environment()?;
    let bytes = bounded(&dir.join("plan.json"), 256 * 1024)?;
    if sha(&bytes) != expected_plan {
        return Err("unexpected plan".into());
    }
    let plan: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let ctx = context(&vars)?;
    if plan["producer"] != "cargo_edit_report.v1"
        || !ctx
            .as_object()
            .ok_or("invalid context")?
            .iter()
            .all(|(k, v)| plan[k] == *v)
    {
        return Err("execution context changed".into());
    }
    let slots: Slots = serde_json::from_value(plan["plan"].clone()).map_err(|e| e.to_string())?;
    check_slots(&slots)?;
    let i = slots
        .iter()
        .position(|(n, _)| n == label)
        .ok_or("unknown label")?;
    let (_, argv) = &slots[i];
    let before = source(&vars)?;
    if i == 0 && (before != plan["base"] || !empty_target()?) {
        return Err("false cold or stale baseline".into());
    }
    if i > 0 {
        let previous: Value = serde_json::from_slice(&bounded(
            &dir.join(format!("{}.json", slots[i - 1].0)),
            1024 * 1024,
        )?)
        .map_err(|e| e.to_string())?;
        if empty_target()?
            || previous["label"] != slots[i - 1].0
            || previous["argv"] != json!(slots[i - 1].1)
            || previous["context"] != expected_plan
            || previous["target_dir_id"] != string("stat", &["-c", "%d:%i", "target"], &vars)?
        {
            return Err("missing or different retained target".into());
        }
    }
    let capture = dir.join(format!("{label}.stdout"));
    let mut f = File::create_new(&capture).map_err(|e| e.to_string())?;
    let timing_dir = Path::new("target/cargo-timings");
    let prior_timings = timing_files(timing_dir);
    let start = Instant::now();
    let mut child = Command::new("cargo")
        .args(&argv[1..])
        .env_clear()
        .envs(&vars)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut pipe = child.stdout.take().ok_or("missing Cargo pipe")?;
    let read = (&mut pipe).take(32 * 1024 * 1024 + 1).read_to_end(&mut raw);
    let overflow = raw.len() > 32 * 1024 * 1024;
    if overflow || read.is_err() {
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let elapsed = start.elapsed().as_secs_f64();
    read.map_err(|e| e.to_string())?;
    if overflow {
        return Err("Cargo observation exceeded 32 MiB".into());
    }
    f.write_all(&raw).map_err(|e| e.to_string())?;
    drop(f);
    let after = source(&vars)?;
    let disk = string("du", &["-s", "-B1", "target"], &vars)
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<i64>().ok());
    let timing = retain_timing(
        timing_dir,
        prior_timings,
        &dir.join(format!("{label}.html")),
    );
    let context_current = context(&vars)? == ctx;
    let target_id = string("stat", &["-c", "%d:%i", "target"], &vars).ok();
    let receipt = json!({
        "label": label, "context": expected_plan, "before": before, "after": after,
        "argv": argv, "status": status.code().unwrap_or(-1),
        "guard": (!context_current).then_some("execution_context_changed"),
        "target_dir_id": target_id, "wall": elapsed,
        "user": null, "system": null, "waited_maxrss_kib": null,
        "target_allocated_bytes": disk, "stdout_sha256": sha(&raw),
        "timings_html_sha256": timing
    });
    let encoded = json_bytes(&receipt)?;
    write_new(&dir.join(format!("{label}.json")), &encoded)?;
    if !status.success() || before != after || !context_current {
        return Err(format!("unsuccessful or changed execution: {status}"));
    }
    Ok(json!({
        "label": label, "receipt_sha256": sha(&encoded), "head": before["head"],
        "tree": before["tree"], "changes_sha256": before["changes_sha256"]
    }))
}
