//! #18668: canonical snapshot materialization for `pr-evidence --canonical-delta`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_root(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{name}-{}-{}", std::process::id(), name.len()))
}

fn run_git(root: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|err| format!("spawn git: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {:?} failed in {}", args, root.display()))
    }
}

fn ripr(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<std::process::Output, String> {
    let binary = env!("CARGO_BIN_EXE_ripr");
    let mut command = Command::new(binary);
    command.args(args).current_dir(root);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().map_err(|err| format!("spawn ripr: {err}"))
}

fn init_boundary_repo(root: &Path) -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/boundary_gap/input");
    let io = |err: std::io::Error| err.to_string();
    std::fs::create_dir_all(root.join("src")).map_err(io)?;
    std::fs::create_dir_all(root.join("tests")).map_err(io)?;
    for relative in ["Cargo.toml", "src/lib.rs", "tests/pricing.rs"] {
        std::fs::copy(fixture.join(relative), root.join(relative)).map_err(io)?;
    }
    run_git(root, &["init", "-q"])?;
    run_git(root, &["config", "core.autocrlf", "false"])?;
    run_git(
        root,
        &["add", "Cargo.toml", "src/lib.rs", "tests/pricing.rs"],
    )?;
    run_git(
        root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "base",
        ],
    )?;
    run_git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    Ok(())
}

#[test]
fn packet_stays_capped_while_canonical_delta_stays_complete() -> Result<(), String> {
    let root = temp_root("ripr-18668-budget");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    let mut lib = std::fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    lib.push_str("\npub fn shipping_fee(weight: i32, free_limit: i32) -> i32 {\n    if weight > free_limit { 5 } else { 0 }\n}\n");
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
    run_git(
        &root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--amend",
            "-m",
            "expanded",
        ],
    )?;

    let env = [
        ("RIPR_PILOT_SEAM_BUDGET", "1"),
        ("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "0"),
    ];
    let packet = ripr(
        &root,
        &[
            "pilot",
            "--root",
            ".",
            "--out",
            "target/packet",
            "--mode",
            "ready",
        ],
        &env,
    )?;
    if !packet.status.success() {
        return Err(format!(
            "pilot packet failed: {}",
            String::from_utf8_lossy(&packet.stderr)
        ));
    }
    let packet_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("target/packet/repo-exposure.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let packet_seams = packet_json
        .get("seams")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);

    let evidence = ripr(
        &root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--base",
            "HEAD",
            "--head",
            "HEAD",
        ],
        &env,
    )?;
    if !evidence.status.success() {
        return Err(format!(
            "canonical delta failed: {}",
            String::from_utf8_lossy(&evidence.stderr)
        ));
    }
    let delta: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("target/ripr/pr/canonical-delta.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    assert_eq!(packet_seams, 1, "packet must stay capped");
    assert_eq!(delta["coverage"]["unknown_items"], 0);
    assert_eq!(
        delta["coverage"]["complete"], true,
        "canonical snapshot must stay complete under a low pilot budget: {delta}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn write_many_seam_library(root: &Path, predicates: usize) -> Result<(), String> {
    let io = |err: std::io::Error| err.to_string();
    let mut library = String::from(
        "pub fn discount(qty: i32, price: i32) -> i32 {\n    if qty >= 10 { (price as f64 * 0.1) as i32 } else { 0 }\n}\n",
    );
    for batch in 0..predicates.div_ceil(50) {
        library.push_str(&format!("mod batch{batch};\n"));
        let mut source = String::new();
        let first = batch * 50;
        for i in first..(first + 50).min(predicates) {
            source.push_str(&format!("pub fn pred{i}(x: i32) -> bool {{ x >= 0 }}\n"));
        }
        std::fs::write(root.join(format!("src/batch{batch}.rs")), source).map_err(io)?;
    }
    std::fs::write(root.join("src/lib.rs"), library).map_err(io)?;
    run_git(root, &["add", "src"])?;
    run_git(
        root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "many seams",
        ],
    )?;
    Ok(())
}

#[test]
fn canonical_delta_past_default_pilot_budget_avoids_comparison_unknown() -> Result<(), String> {
    let root = temp_root("ripr-18668-many");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    write_many_seam_library(&root, 1_010)?;
    let mut lib = std::fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    lib = lib.replace("qty >= 10", "qty > 10");
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
    run_git(&root, &["add", "src/lib.rs"])?;
    run_git(
        &root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "weaken boundary",
        ],
    )?;

    let evidence = ripr(
        &root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--base",
            "HEAD^",
            "--head",
            "HEAD",
        ],
        &[],
    )?;
    if !evidence.status.success() {
        return Err(format!(
            "pr-evidence --canonical-delta failed: {}",
            String::from_utf8_lossy(&evidence.stderr)
        ));
    }
    let delta_path = root.join("target/ripr/pr/canonical-delta.json");
    let delta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&delta_path).map_err(|e| e.to_string())?)
            .map_err(|err| err.to_string())?;
    assert_eq!(delta["base"]["available"], true);
    assert_eq!(delta["head"]["available"], true);
    assert_eq!(delta["base"]["status"], "complete");
    assert_eq!(delta["head"]["status"], "complete");
    assert_eq!(delta["coverage"]["ambiguous_items"], 0);
    let limitations = delta
        .get("limitations")
        .and_then(serde_json::Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    assert_eq!(
        limitations, 0,
        "canonical snapshots must not inherit pilot seam or byte caps: {delta}"
    );
    assert!(
        delta["coverage"]["head_items"].as_u64().unwrap_or(0) > 2000,
        "expected an uncapped snapshot past the default pilot inventory cap: {delta}"
    );
    let deltas = delta
        .get("deltas")
        .and_then(serde_json::Value::as_array)
        .ok_or("missing deltas")?;
    let discount = deltas
        .iter()
        .find(|entry| {
            entry
                .get("head_location")
                .and_then(|loc| loc.get("file"))
                .and_then(|value| value.as_str())
                == Some("src/lib.rs")
        })
        .ok_or_else(|| format!("missing discount weakening delta: {delta}"))?;
    assert_eq!(
        discount
            .get("delta_attribution")
            .and_then(|value| value.as_str()),
        Some("changed_surface_existing"),
        "known weakening must stay attributable when the snapshot is uncapped: {discount}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn canonical_delta_skips_python_first_use_while_packet_runs_it() -> Result<(), String> {
    let root = temp_root("ripr-18668-python");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    std::fs::write(
        root.join("pricing.py"),
        "def discount(qty, price):\n    if qty >= 10:\n        return price * 0.1\n    return 0\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(&root, &["add", "pricing.py"])?;
    run_git(
        &root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "python",
        ],
    )?;
    std::fs::write(
        root.join("pricing.py"),
        "def discount(qty, price):\n    if qty > 10:\n        return price * 0.1\n    return 0\n",
    )
    .map_err(|e| e.to_string())?;

    let evidence = ripr(
        &root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--base",
            "HEAD",
            "--head",
            "HEAD",
        ],
        &[],
    )?;
    if !evidence.status.success() {
        return Err(String::from_utf8_lossy(&evidence.stderr).to_string());
    }
    assert!(
        !root.join("target/ripr/pilot/pilot-summary.json").is_file(),
        "canonical-delta must not run packet-only summary work"
    );

    let packet = ripr(
        &root,
        &[
            "pilot",
            "--root",
            ".",
            "--out",
            "target/packet",
            "--mode",
            "ready",
        ],
        &[],
    )?;
    if !packet.status.success() {
        return Err(String::from_utf8_lossy(&packet.stderr).to_string());
    }
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("target/packet/pilot-summary.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    assert!(
        summary.get("python_first_use").is_some(),
        "packet mode should run the Python first-use scan: {summary}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn canonical_delta_accepts_workspace_introduced_at_head() -> Result<(), String> {
    let root = temp_root("ripr-18668-new-dir");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    run_git(
        &root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
    )?;

    std::fs::create_dir_all(root.join("member/src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("member/Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("member/src/lib.rs"),
        "pub fn member_flag(x: i32) -> bool { x >= 0 }\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(&root, &["add", "member"])?;
    run_git(
        &root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "add member",
        ],
    )?;

    let evidence = ripr(
        &root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--root",
            "member",
            "--base",
            "HEAD^",
            "--head",
            "HEAD",
        ],
        &[],
    )?;
    if !evidence.status.success() {
        return Err(format!(
            "expected success for new subtree at head: {}",
            String::from_utf8_lossy(&evidence.stderr)
        ));
    }

    let refused = ripr(
        &root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--base",
            "not-a-real-revision",
            "--head",
            "HEAD",
        ],
        &[],
    )?;
    assert!(
        !refused.status.success(),
        "invalid base revision must still error"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    run_git(
        root,
        &[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-a",
            "-m",
            message,
        ],
    )
}

fn weaken_boundary(root: &Path) -> Result<(), String> {
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        lib.replace(
            "amount >= discount_threshold",
            "amount > discount_threshold",
        ),
    )
    .map_err(|e| e.to_string())?;
    commit_all(root, "change boundary")
}

fn canonical_delta_stderr(root: &Path, env: &[(&str, &str)]) -> Result<String, String> {
    let output = ripr(
        root,
        &[
            "pr-evidence",
            "--canonical-delta",
            "--base",
            "HEAD^",
            "--head",
            "HEAD",
        ],
        env,
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(format!("canonical delta failed: {stderr}"));
    }
    Ok(stderr)
}

#[test]
fn canonical_delta_snapshots_report_no_cache_trouble_of_their_own() -> Result<(), String> {
    let root = temp_root("ripr-21567-quiet");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    weaken_boundary(&root)?;

    let stderr = canonical_delta_stderr(&root, &[])?;
    assert!(
        !stderr.contains("cache"),
        "ripr's own snapshot directories must not raise cache warnings: {stderr}"
    );

    // A cache base outside the snapshot trees outlives the run and stays in use.
    let relocated = temp_root("ripr-21567-relocated-cache");
    let _ = std::fs::remove_dir_all(&relocated);
    let relocated_text = relocated.to_str().ok_or("non-UTF-8 temp path")?;
    let stderr = canonical_delta_stderr(&root, &[("RIPR_CACHE_DIR", relocated_text)])?;
    assert!(!stderr.contains("cache entry ignored"), "{stderr}");
    assert!(
        relocated.join("repo-file-facts").is_dir(),
        "RIPR_CACHE_DIR outside the snapshot must still be written"
    );
    let _ = std::fs::remove_dir_all(&relocated);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn canonical_delta_still_reports_a_cache_the_revision_commits() -> Result<(), String> {
    let root = temp_root("ripr-21567-committed-cache");
    let _ = std::fs::remove_dir_all(&root);
    init_boundary_repo(&root)?;
    let shipped = root.join("target/ripr/cache/repo-file-facts");
    std::fs::create_dir_all(&shipped).map_err(|e| e.to_string())?;
    std::fs::write(shipped.join("planted.json"), "{}").map_err(|e| e.to_string())?;
    run_git(&root, &["add", "-f", "target/ripr/cache"])?;
    commit_all(&root, "ship a cache")?;
    weaken_boundary(&root)?;

    let stderr = canonical_delta_stderr(&root, &[])?;
    assert!(
        stderr.contains("cache entry ignored"),
        "repository-shipped cache files must stay refused and reported: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
