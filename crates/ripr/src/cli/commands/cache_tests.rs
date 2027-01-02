#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// A working directory that cannot be canonicalized names the fix
/// instead of stopping at the OS error (#16019).
#[test]
fn unresolvable_current_dir_names_the_fix() -> Result<(), String> {
    let missing = std::env::temp_dir()
        .join(format!("ripr-cache-absent-{}", std::process::id()))
        .join("cwd");
    let error = match cache_dir_for_current_dir(&missing, Err(std::env::VarError::NotPresent)) {
        Ok(dir) => return Err(format!("missing directory resolved to {dir:?}")),
        Err(error) => error,
    };
    let wanted =
        "; check that the current directory exists and you can read it, or pass `--root <dir>`";
    if error.starts_with("resolve cache workspace root from ") && error.ends_with(wanted) {
        Ok(())
    } else {
        Err(format!("unexpected refusal: {error}"))
    }
}

// #7487: the clear refusal for a symlink alias names the real directory
// through the shared human renderer, not the verbatim `\\?\` spelling.

#[test]
fn symlink_refusal_detail_strips_windows_verbatim_prefix() {
    let verbatim = PathBuf::from(format!(r"\\?\{}\work\target\ripr\cache", "F:"));
    let windows = symlink_refusal_detail(&verbatim, true);
    assert!(
        windows.contains(&format!("symlink to {}/work/target/ripr/cache;", "F:")),
        "{windows}"
    );
    assert!(!windows.contains(r"\\?\"), "{windows}");
    let unix = symlink_refusal_detail(&verbatim, false);
    assert!(
        unix.contains(&verbatim.to_string_lossy().to_string()),
        "{unix}"
    );
}

fn cache_contents(root: &Path) -> Result<std::collections::BTreeMap<PathBuf, Vec<u8>>, String> {
    fn walk(
        root: &Path,
        dir: &Path,
        files: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                walk(root, &path, files)?;
            } else {
                files.insert(
                    path.strip_prefix(root)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                    fs::read(&path).map_err(|error| error.to_string())?,
                );
            }
        }
        Ok(())
    }
    let mut files = std::collections::BTreeMap::new();
    walk(root, root, &mut files)?;
    Ok(files)
}

#[test]
fn export_current_snapshot_through_command_preserves_source_and_bounds_history()
-> Result<(), String> {
    // The export input witness reads the effective seam limit twice; hold
    // the cap mutators off so an in-process pilot or repair test cannot
    // move the limit between the reads (#12421).
    let _seam_limit_mutators = crate::analysis::hold_seam_limit_mutators();
    let root = temp_dir("export-history");
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    // Seed with the config `cache export` loads for this root: under the
    // checkout an ancestor `ripr.toml` applies (#16130).
    let config = crate::config::load_for_root(&root)?;
    let source_cache = crate::analysis::seam_cache::cache_base_dir(&root);
    for value in [3, 5, 7] {
        fs::write(
            root.join("src/lib.rs"),
            format!("pub fn threshold(x: u32) -> bool {{ x > {value} }}\n"),
        )
        .map_err(|error| error.to_string())?;
        crate::analysis::inventory_classified_seams_report_at_with_config(&root, &config)?;
        let source_before = crate::analysis::seam_cache::inspect_cache_root(&source_cache);
        let source_bytes = cache_contents(&source_cache)?;
        let output = root.join(format!("export-{value}"));
        run(&[
            "export".to_owned(),
            "--root".to_owned(),
            root.to_string_lossy().into_owned(),
            "--out".to_owned(),
            output.to_string_lossy().into_owned(),
        ])?;
        let exported = crate::analysis::seam_cache::inspect_cache_root(&output);
        assert_eq!(
            exported.entry_count, 2,
            "one current classified entry and one current file fact, independent of \
                 history (#19043: the classified walk no longer publishes a compact entry)"
        );
        let source_after = crate::analysis::seam_cache::inspect_cache_root(&source_cache);
        assert_eq!(source_before.entry_count, source_after.entry_count);
        assert_eq!(
            source_before.total_size_bytes,
            source_after.total_size_bytes
        );
        assert_eq!(source_bytes, cache_contents(&source_cache)?);
        assert!(
            run(&[
                "export".to_owned(),
                "--root".to_owned(),
                root.to_string_lossy().into_owned(),
                "--out".to_owned(),
                output.to_string_lossy().into_owned()
            ])
            .is_err(),
            "existing output is never overwritten"
        );
        assert_eq!(source_bytes, cache_contents(&source_cache)?);
    }
    let source_bytes = cache_contents(&source_cache)?;
    let unavailable_config = root.join(".cargo/config.toml");
    assert!(!unavailable_config.exists());
    fs::create_dir_all(&unavailable_config).map_err(|error| error.to_string())?;
    let refused_output = root.join("export-unavailable");
    assert!(!refused_output.exists());
    let refusal = run(&[
        "export".to_owned(),
        "--root".to_owned(),
        root.to_string_lossy().into_owned(),
        "--out".to_owned(),
        refused_output.to_string_lossy().into_owned(),
    ])
    .err()
    .ok_or("unavailable Cargo identity unexpectedly exported")?;
    assert!(refusal.contains("cargo_configuration_identity_unavailable"));
    assert!(!refused_output.exists(), "refuse before creating output");
    assert_eq!(source_bytes, cache_contents(&source_cache)?);
    fs::remove_dir(&unavailable_config).map_err(|error| error.to_string())?;
    run(&[
        "export".to_owned(),
        "--root".to_owned(),
        root.to_string_lossy().into_owned(),
        "--out".to_owned(),
        refused_output.to_string_lossy().into_owned(),
    ])?;
    assert_eq!(source_bytes, cache_contents(&source_cache)?);
    assert_eq!(
        crate::analysis::seam_cache::inspect_cache_root(&refused_output).entry_count,
        2
    );
    let overlap = source_cache.join("nested-export");
    assert!(
        run(&[
            "export".to_owned(),
            "--root".to_owned(),
            root.to_string_lossy().into_owned(),
            "--out".to_owned(),
            overlap.to_string_lossy().into_owned()
        ])
        .is_err()
    );
    assert!(!overlap.exists());
    fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn export_preserves_relative_analysis_root_identity() -> Result<(), String> {
    // Cargo's package cwd and the workspace TMPDIR need not coincide.
    // Put this owned fixture under the actual cwd to retain a relative root.
    // Hold the cwd lock for the whole test: other tests `chdir` while it
    // runs, which made the relative root vanish (#12989).
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    // Same double-read of the effective seam limit, same exposure to an
    // in-process pilot or repair test moving it (#12421).
    let _seam_limit_mutators = crate::analysis::hold_seam_limit_mutators();
    let current = std::env::current_dir().map_err(|error| error.to_string())?;
    let unique = temp_dir("export-relative-root");
    let name = unique
        .file_name()
        .ok_or("relative fixture needs a leaf name")?;
    let relative = PathBuf::from("target").join(name);
    let root = current.join(&relative);
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/lib.rs"),
        b"pub fn threshold(x: u32) -> bool { x > 3 }\n",
    )
    .map_err(|error| error.to_string())?;
    // Seed with the config `cache export` loads for this root: the
    // checkout's root `ripr.toml` is an ancestor of `target/` (#16130).
    crate::analysis::inventory_classified_seams_report_at_with_config(
        &relative,
        &crate::config::load_for_root(&relative)?,
    )?;
    let output = root.join("export");
    run(&[
        "export".to_owned(),
        "--root".to_owned(),
        relative.to_string_lossy().into_owned(),
        "--out".to_owned(),
        output.to_string_lossy().into_owned(),
    ])?;
    assert_eq!(
        crate::analysis::seam_cache::inspect_cache_root(&output).entry_count,
        2
    );
    fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn export_parser_requires_one_destination_and_keeps_its_flags_separate() -> Result<(), String> {
    let parsed = parse_export_args(&["--out".to_owned(), "snapshot".to_owned()])?;
    assert_eq!(parsed, (None, PathBuf::from("snapshot")));
    for args in [
        vec![],
        vec!["--out", "--root", "x"],
        vec!["--out", "a", "--out", "b"],
        vec!["--force"],
    ] {
        if parse_export_args(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_ok() {
            return Err("invalid export arguments unexpectedly accepted".to_owned());
        }
    }
    assert!(unknown_argument("cache export", "--oot").contains("--out"));
    Ok(())
}

fn temp_dir(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-cache-{label}-{}-{nonce}-{sequence}",
        std::process::id()
    ))
}

fn remove_base(base: &Path) -> Result<(), String> {
    if base.exists() {
        fs::remove_dir_all(base).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn populated_cache_root(label: &str) -> Result<(PathBuf, PathBuf), String> {
    let base = temp_dir(label);
    let cache_dir = base.join("target").join("ripr").join("cache");
    fs::create_dir_all(cache_dir.join("repo-seam-facts")).map_err(|error| error.to_string())?;
    fs::write(cache_dir.join("repo-seam-facts").join("entry.json"), b"{}")
        .map_err(|error| error.to_string())?;
    Ok((base, cache_dir))
}

/// Two owned layers plus a sibling file `cache clear` must preserve (#20771).
fn populated_multi_layer_cache(label: &str) -> Result<(PathBuf, PathBuf), String> {
    let (base, cache_dir) = populated_cache_root(label)?;
    let file_facts = cache_dir.join("repo-file-facts");
    fs::create_dir_all(&file_facts).map_err(|error| error.to_string())?;
    fs::write(file_facts.join("entry.json"), b"abcd").map_err(|error| error.to_string())?;
    fs::write(cache_dir.join("sibling-preserved.txt"), b"keep")
        .map_err(|error| error.to_string())?;
    Ok((base, cache_dir))
}

#[test]
fn missing_cache_is_reported_without_fabricated_counts() -> Result<(), String> {
    let path = temp_dir("missing");
    let status = inspect_cache_dir(&path);
    let expected = CacheStatus {
        state: "not_found",
        total_size_bytes: 0,
        entry_count: 0,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    if status != expected {
        return Err(format!("expected {expected:?}, got {status:?}"));
    }
    Ok(())
}

#[test]
fn status_and_argument_contracts_remain_stable() -> Result<(), String> {
    let status = CacheStatus {
        state: "partial",
        total_size_bytes: 12,
        entry_count: 2,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    let cache_dir = Path::new("target/ripr/cache");
    let human = render_status(cache_dir, None, &status, Reclaimable::default(), false)?;
    for expected in ["Status: partial", "Total size: 12 bytes", "Entries: 2"] {
        if !human.contains(expected) {
            return Err(format!("human output omitted `{expected}`: {human}"));
        }
    }
    let json = render_status(cache_dir, None, &status, Reclaimable::default(), true)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    if value.get("status").and_then(serde_json::Value::as_str) != Some("partial")
        || value.get("entry_count").and_then(serde_json::Value::as_u64) != Some(2)
    {
        return Err(format!("JSON status output drifted: {json}"));
    }
    if parse_status_args(&["--jsonn".to_string()])
        .err()
        .is_none_or(|error| !error.contains("Did you mean `--json`?"))
    {
        return Err("cache status typo did not fail with the expected suggestion".to_string());
    }
    let (_, parsed) = parse_clear_args(&["--dry-run".to_string(), "--force".to_string()])?;
    if parsed
        != (ClearOptions {
            dry_run: true,
            force: true,
        })
    {
        return Err(format!("unexpected clear options: {parsed:?}"));
    }
    if parse_clear_args(&["--forced".to_string()]).is_ok() {
        return Err("unknown cache clear argument was accepted".to_string());
    }
    Ok(())
}

/// #7047: status reports what the next prune removes, in both renderers,
/// and stays silent in human output when nothing is reclaimable.
#[test]
fn render_status_reports_reclaimable_file_fact_bytes() -> Result<(), String> {
    let cache_dir = Path::new("/work/repo/target/ripr/cache");
    let status = CacheStatus {
        state: "ok",
        total_size_bytes: 900,
        entry_count: 9,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    let reclaimable = Reclaimable {
        entry_count: 3,
        size_bytes: 300,
    };
    let human = render_status_for_host(cache_dir, None, &status, reclaimable, false, false)?;
    let json = render_status_for_host(cache_dir, None, &status, reclaimable, true, false)?;
    let quiet = render_status_for_host(
        cache_dir,
        None,
        &status,
        Reclaimable::default(),
        false,
        false,
    )?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    assert!(
        human.contains(
            "Reclaimable: 300 bytes in 3 file-fact entries from older cache schemas or unused ripr builds"
        ),
        "{human}"
    );
    assert!(!quiet.contains("Reclaimable"), "{quiet}");
    assert_eq!(parsed["reclaimable_entry_count"], 3);
    assert_eq!(parsed["reclaimable_size_bytes"], 300);
    assert_eq!(parsed["schema_version"], "0.3");
    Ok(())
}

/// The status aggregate reads the real store layout: a Rust file-fact
/// schema directory older than this build's counts, the current build's
/// own entry and the use markers do not.
#[test]
fn file_fact_reclaimable_counts_stale_rust_schema_entries() -> Result<(), String> {
    let base = temp_dir("reclaimable");
    let layer = base.join("repo-file-facts");
    let stale = layer.join("1.0");
    let markers = layer.join(".build-use");
    fs::create_dir_all(&stale).map_err(|error| error.to_string())?;
    fs::create_dir_all(&markers).map_err(|error| error.to_string())?;
    fs::write(stale.join("a.json"), b"0123456789").map_err(|error| error.to_string())?;
    fs::write(markers.join("m"), b"x").map_err(|error| error.to_string())?;
    let reclaimable = file_fact_reclaimable(&base);
    let empty = file_fact_reclaimable(&base.join("missing"));
    let _ = fs::remove_dir_all(&base);
    assert_eq!(
        reclaimable,
        Reclaimable {
            entry_count: 1,
            size_bytes: 10
        }
    );
    assert_eq!(empty, Reclaimable::default());
    Ok(())
}

fn cache_args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

/// `--root` needs a real path: a missing value, an empty value, and a
/// following flag are refused instead of being read as the root.
#[test]
fn cache_root_flag_refuses_a_missing_empty_or_flag_shaped_value() {
    for args in [
        cache_args(&["--root"]),
        cache_args(&["--root", ""]),
        cache_args(&["--root", "--json"]),
        cache_args(&["--json", "--root"]),
    ] {
        assert_eq!(
            parse_status_args(&args),
            Err(
                "cache status --root requires a path; pass the path right after --root".to_string()
            ),
            "status {args:?}"
        );
    }
    for args in [
        cache_args(&["--root"]),
        cache_args(&["--root", ""]),
        cache_args(&["--root", "--force"]),
        cache_args(&["--force", "--root"]),
    ] {
        assert_eq!(
            parse_clear_args(&args),
            Err("cache clear --root requires a path; pass the path right after --root".to_string()),
            "clear {args:?}"
        );
    }
}

/// The root and the flags parse the same in any order, and no flag is
/// implied: `cache clear --root PATH` alone never carries `--force`.
#[test]
fn cache_root_flag_is_order_independent_and_implies_no_other_flag() {
    assert_eq!(parse_status_args(&[]), Ok((None, false)));
    assert_eq!(
        parse_status_args(&cache_args(&["--root", "ws"])),
        Ok((Some(PathBuf::from("ws")), false))
    );
    for args in [
        cache_args(&["--root", "ws", "--json"]),
        cache_args(&["--json", "--root", "ws"]),
    ] {
        assert_eq!(
            parse_status_args(&args),
            Ok((Some(PathBuf::from("ws")), true)),
            "status {args:?}"
        );
    }

    assert_eq!(parse_clear_args(&[]), Ok((None, ClearOptions::default())));
    assert_eq!(
        parse_clear_args(&cache_args(&["--root", "ws"])),
        Ok((
            Some(PathBuf::from("ws")),
            ClearOptions {
                dry_run: false,
                force: false,
            }
        ))
    );
    assert_eq!(
        parse_clear_args(&cache_args(&["--root", "ws", "--dry-run"])),
        Ok((
            Some(PathBuf::from("ws")),
            ClearOptions {
                dry_run: true,
                force: false,
            }
        ))
    );
    assert_eq!(
        parse_clear_args(&cache_args(&["--force", "--root", "ws"])),
        Ok((
            Some(PathBuf::from("ws")),
            ClearOptions {
                dry_run: false,
                force: true,
            }
        ))
    );
}

/// A repeated `--root` is absorbed only when it names the same path; two
/// different roots refuse and name both, so neither cache is acted on.
#[test]
fn cache_root_flag_absorbs_an_identical_repeat_and_refuses_a_conflict() {
    assert_eq!(
        parse_status_args(&cache_args(&["--root", "a", "--json", "--root", "a"])),
        Ok((Some(PathBuf::from("a")), true))
    );
    assert_eq!(
        parse_status_args(&cache_args(&["--root", "a", "--root", "b"])),
        Err("cache status takes --root once (got 'a' and 'b')".to_string())
    );
    assert_eq!(
        parse_clear_args(&cache_args(&["--root", "a", "--force", "--root", "a"])),
        Ok((
            Some(PathBuf::from("a")),
            ClearOptions {
                dry_run: false,
                force: true,
            }
        ))
    );
    assert_eq!(
        parse_clear_args(&cache_args(&["--root", "a", "--force", "--root", "b"])),
        Err("cache clear takes --root once (got 'a' and 'b')".to_string())
    );
}

/// Each subcommand accepts only its own flags, and a stray positional is
/// refused rather than read as a root.
#[test]
fn cache_status_and_clear_refuse_each_others_flags_and_positionals() -> Result<(), String> {
    assert_eq!(
        parse_status_args(&cache_args(&["ws"])),
        Err("unknown cache status argument \"ws\". Run `ripr cache status --help`.".to_string())
    );
    assert_eq!(
        parse_clear_args(&cache_args(&["--force", "ws"])),
        Err("unknown cache clear argument \"ws\". Run `ripr cache clear --help`.".to_string())
    );
    for flag in ["--force", "--dry-run"] {
        let Err(message) = parse_status_args(&cache_args(&[flag])) else {
            return Err(format!("cache status accepted the clear flag {flag}"));
        };
        assert!(
            message.starts_with(&format!("unknown cache status argument {flag:?}.")),
            "{message}"
        );
    }
    let Err(message) = parse_clear_args(&cache_args(&["--force", "--json"])) else {
        return Err("cache clear accepted the status flag --json".to_string());
    };
    assert!(
        message.starts_with("unknown cache clear argument \"--json\"."),
        "{message}"
    );
    Ok(())
}

/// #7326: `cache status` / `cache clear` printed `Path::display()` of a
/// canonical Windows path, leaking the verbatim prefix that `ripr doctor`
/// already strips through `output::path::human_path`. JSON keeps the raw
/// spelling. `run_clear` prints the same `cache_dir_human_line` helper.
#[test]
fn render_status_human_cache_dir_strips_windows_verbatim_prefix() -> Result<(), String> {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shape is assembled from parts.
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\code\myrepo\target\ripr\cache");
    let cache_dir = Path::new(&verbatim);
    let status = CacheStatus {
        state: "ok",
        total_size_bytes: 0,
        entry_count: 0,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    let human = render_status_for_host(
        cache_dir,
        None,
        &status,
        Reclaimable::default(),
        false,
        true,
    )?;
    let expected = format!("Cache dir: {drive}/code/myrepo/target/ripr/cache");
    let first = human.lines().next().unwrap_or("");
    if first != expected {
        return Err(format!(
            "Windows human Cache dir leaked verbatim spelling: {human}"
        ));
    }
    if first.contains(r"\\?\") {
        return Err(format!(
            "Windows human Cache dir still has verbatim prefix: {human}"
        ));
    }
    let unix = render_status_for_host(
        cache_dir,
        None,
        &status,
        Reclaimable::default(),
        false,
        false,
    )?;
    let unix_first = unix.lines().next().unwrap_or("");
    if unix_first != format!("Cache dir: {verbatim}") {
        return Err(format!(
            "Unix human Cache dir must keep verbatim text as a filename: {unix}"
        ));
    }
    let json =
        render_status_for_host(cache_dir, None, &status, Reclaimable::default(), true, true)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let machine = cache_dir.display().to_string();
    if value.get("cache_dir").and_then(serde_json::Value::as_str) != Some(machine.as_str()) {
        return Err(format!(
            "JSON cache_dir must keep Path::display identity, got: {json}"
        ));
    }
    let hosted = render_status(cache_dir, None, &status, Reclaimable::default(), false)?;
    if hosted.lines().next() != Some(cache_dir_human_line(cache_dir).as_str()) {
        return Err(format!(
            "host render_status Cache dir must use human_path: {hosted}"
        ));
    }
    if cache_dir_human_line_for_host(cache_dir, true) != expected {
        return Err("cache clear header helper drifted from status renderer".to_string());
    }
    Ok(())
}

/// #7343: the human `Real dir:` alias line still used `Path::display()`
/// after #7326 routed only `Cache dir:` through `human_path`. JSON
/// `real_cache_dir` keeps the raw spelling. Proved through
/// `render_status_for_host` so Windows stripping is covered without a
/// native Windows host.
#[test]
fn render_status_human_real_dir_strips_windows_verbatim_prefix() -> Result<(), String> {
    let drive = "F:";
    let alias = format!(r"{drive}\code\myrepo\target\ripr\cache-alias");
    let verbatim = format!(r"\\?\{drive}\code\myrepo\target\ripr\cache");
    let cache_dir = Path::new(&alias);
    let real_dir = Path::new(&verbatim);
    let status = CacheStatus {
        state: "ok",
        total_size_bytes: 0,
        entry_count: 0,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    let none_human = render_status_for_host(
        cache_dir,
        None,
        &status,
        Reclaimable::default(),
        false,
        true,
    )?;
    if none_human.lines().any(|line| line.starts_with("Real dir:")) {
        return Err(format!(
            "Real dir line must appear only when real_dir is Some: {none_human}"
        ));
    }
    let human = render_status_for_host(
        cache_dir,
        Some(real_dir),
        &status,
        Reclaimable::default(),
        false,
        true,
    )?;
    let expected_path = format!("{drive}/code/myrepo/target/ripr/cache");
    let expected = format!(
        "Real dir: {expected_path} (inspected through the symlink/junction alias; \
             ripr check reads and writes the cache through it, while \
             `ripr cache clear` requires the real path)"
    );
    let real_line = human
        .lines()
        .find(|line| line.starts_with("Real dir:"))
        .unwrap_or("");
    if real_line != expected {
        return Err(format!(
            "Windows human Real dir leaked verbatim spelling: {human}"
        ));
    }
    if real_line.contains(r"\\?\") {
        return Err(format!(
            "Windows human Real dir still has verbatim prefix: {human}"
        ));
    }
    let unix = render_status_for_host(
        cache_dir,
        Some(real_dir),
        &status,
        Reclaimable::default(),
        false,
        false,
    )?;
    let unix_real = unix
        .lines()
        .find(|line| line.starts_with("Real dir:"))
        .unwrap_or("");
    if !unix_real.starts_with(&format!("Real dir: {verbatim} ")) {
        return Err(format!(
            "Unix human Real dir must keep verbatim text as a filename: {unix}"
        ));
    }
    let json = render_status_for_host(
        cache_dir,
        Some(real_dir),
        &status,
        Reclaimable::default(),
        true,
        true,
    )?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let machine = real_dir.display().to_string();
    if value
        .get("real_cache_dir")
        .and_then(serde_json::Value::as_str)
        != Some(machine.as_str())
    {
        return Err(format!(
            "JSON real_cache_dir must keep Path::display identity, got: {json}"
        ));
    }
    if value
        .get("via_symlink")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        return Err(format!(
            "JSON via_symlink must stay true for an alias: {json}"
        ));
    }
    if real_dir_human_line_for_host(real_dir, true) != expected {
        return Err("real dir helper drifted from status renderer".to_string());
    }
    Ok(())
}

#[test]
fn relocated_and_default_cache_resolution_remain_supported() -> Result<(), String> {
    let workspace = temp_dir("workspace");
    let relocated = temp_dir("relocated");
    let resolved = cache_dir_for_root(&workspace, Ok(relocated.display().to_string()));
    if resolved != relocated {
        return Err(format!(
            "expected relocated cache root {relocated:?}, got {resolved:?}"
        ));
    }

    let nested = workspace.join("crates").join("member");
    fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    fs::write(
        workspace.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/member\"]\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        nested.join("Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    let default = cache_dir_for_current_dir(&nested, Err(std::env::VarError::NotPresent))?;
    let expected = fs::canonicalize(&workspace)
        .map_err(|error| error.to_string())?
        .join("target")
        .join("ripr")
        .join("cache");
    remove_base(&workspace)?;
    if default != expected {
        return Err(format!(
            "nested workspace cache resolved to {default:?}, expected {expected:?}"
        ));
    }
    Ok(())
}

#[test]
fn explicit_root_resolves_the_checked_cache_and_hint_follows_the_refusal_reason()
-> Result<(), String> {
    let root = temp_dir("explicit-root");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let absolute = std::path::absolute(&root).map_err(|error| error.to_string())?;
    let expected = absolute.join("target").join("ripr").join("cache");
    let resolved = cache_dir_for_explicit_root(&root, Err(std::env::VarError::NotPresent))?;
    if resolved != expected {
        return Err(format!(
            "--root resolved {resolved:?}, expected {expected:?}"
        ));
    }
    // An explicit RIPR_CACHE_DIR still wins over --root.
    let relocated = temp_dir("explicit-root-env");
    let env_resolved = cache_dir_for_explicit_root(&root, Ok(relocated.display().to_string()))?;
    if env_resolved != relocated {
        return Err(format!("env override lost to --root: {env_resolved:?}"));
    }
    if cache_dir_for_explicit_root(&root.join("missing"), Err(std::env::VarError::NotPresent))
        .is_ok()
    {
        return Err("a missing --root must be an error".to_string());
    }
    // Hint: clearable root keeps the generic command (with --root echoed);
    // a refused root names the reason and no longer recommends --force.
    let generic = cleanup_hint(&expected, Some(&root), false);
    if !generic.contains("`ripr cache clear --root ") || generic.contains("would refuse") {
        return Err(format!("generic hint drifted: {generic}"));
    }
    // RIPR_CACHE_DIR governs: the hint must not echo --root.
    let governed = cleanup_hint(&expected, Some(&root), true);
    if governed.contains("--root") {
        return Err(format!("env-governed hint echoed --root: {governed}"));
    }
    // A root with spaces is quoted by the shared shell-argument renderer.
    let spaced = cleanup_hint(&expected, Some(Path::new("/tmp/a b")), false);
    if !spaced.contains("--root '/tmp/a b'") && !spaced.contains("--root \"/tmp/a b\"") {
        return Err(format!("spaced root not quoted: {spaced}"));
    }
    // Refusals the dry-run clear owns beyond the root shape: an absolute
    // root holding only unowned files, and a layer that is a regular file.
    let unowned = temp_dir("hint-unowned");
    fs::create_dir_all(&unowned).map_err(|error| error.to_string())?;
    fs::write(unowned.join("unowned.txt"), b"x").map_err(|error| error.to_string())?;
    let unowned_hint = cleanup_hint(&unowned, None, false);
    let impostor = temp_dir("hint-impostor");
    fs::create_dir_all(&impostor).map_err(|error| error.to_string())?;
    fs::write(impostor.join("repo-file-facts"), b"x").map_err(|error| error.to_string())?;
    let impostor_hint = cleanup_hint(&impostor, None, false);
    remove_base(&unowned)?;
    remove_base(&impostor)?;
    for (label, hint) in [("unowned", &unowned_hint), ("impostor", &impostor_hint)] {
        if !hint.contains("would refuse to clear it")
            || hint.contains("cache clear --force`")
            || hint.contains("..")
        {
            return Err(format!("{label} root hint must carry the refusal: {hint}"));
        }
    }
    let refused = cleanup_hint(Path::new("relative/cache"), None, false);
    if !refused.contains("would refuse to clear it")
        || !refused.contains("absolute path")
        || refused.contains("`ripr cache clear --force`")
    {
        return Err(format!("refusal hint drifted: {refused}"));
    }
    remove_base(&root)?;
    Ok(())
}

#[test]
fn clear_refuses_empty_relative_near_root_and_traversing_paths() -> Result<(), String> {
    for candidate in ["", "target/ripr/cache", "/", "/onlyone"] {
        if clear_cache_dir(Path::new(candidate), ClearOptions::default()).is_ok() {
            return Err(format!("clear accepted unsafe path {candidate:?}"));
        }
    }

    let base = temp_dir("traversal-bait");
    fs::create_dir_all(&base).map_err(|error| error.to_string())?;
    let sentinel = base.join("do-not-delete.txt");
    fs::write(&sentinel, b"sentinel").map_err(|error| error.to_string())?;
    let traversing = base
        .join("target")
        .join("ripr")
        .join("cache")
        .join("..")
        .join("..")
        .join("..");
    let result = clear_cache_dir(
        &traversing,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let persisted = sentinel.is_file();
    remove_base(&base)?;
    if result.is_ok() || !persisted {
        return Err("traversing cache path was accepted or deleted its sentinel".to_string());
    }
    Ok(())
}

#[test]
fn clear_refuses_unknown_only_root() -> Result<(), String> {
    let root = temp_dir("not-a-cache");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let sentinel = root.join("notes.txt");
    fs::write(&sentinel, b"user data").map_err(|error| error.to_string())?;
    let result = clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let persisted = sentinel.is_file();
    remove_base(&root)?;
    match result {
        Ok(message) => Err(format!("clear accepted an unknown-only root: {message}")),
        Err(error) if !error.contains("no independently recognized") => {
            Err(format!("unexpected refusal message: {error}"))
        }
        Err(_) if !persisted => Err("clear deleted an unrelated file".to_string()),
        Err(_) => Ok(()),
    }
}

#[test]
fn clear_requires_force_and_dry_run_matches_the_owned_plan() -> Result<(), String> {
    let (base, cache_dir) = populated_cache_root("confirmation")?;
    let refused = clear_cache_dir(&cache_dir, ClearOptions::default());
    if refused
        .err()
        .is_none_or(|error| !error.contains("--force") || !error.contains("repo-seam-facts"))
    {
        remove_base(&base)?;
        return Err("non-empty cache layer did not require --force".to_string());
    }
    let dry_run = clear_cache_dir(
        &cache_dir,
        ClearOptions {
            dry_run: true,
            force: true,
        },
    )?;
    let still_present = cache_dir.join("repo-seam-facts").is_dir();
    remove_base(&base)?;
    if !still_present
        // #7753: regression pin — the count-aware form must read "1 entry".
        || !dry_run.contains("1 entry")
        || dry_run.contains("1 entries")
        || !dry_run.contains("repo-seam-facts")
        || !dry_run.contains("unrelated siblings would remain")
    {
        return Err(format!(
            "dry-run plan was not exact and non-destructive: {dry_run}"
        ));
    }
    Ok(())
}

#[test]
fn clear_removes_only_owned_layers_and_preserves_mixed_root() -> Result<(), String> {
    let root = temp_dir("mixed-root");
    let layer = root.join("repo-file-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let sentinel = root.join("KEEP.txt");
    fs::write(&sentinel, b"user data").map_err(|error| error.to_string())?;

    let result = clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let layer_removed = !layer.exists();
    let sentinel_survived = sentinel.is_file();
    let root_survived = root.is_dir();
    remove_base(&root)?;

    if !layer_removed || !sentinel_survived || !root_survived {
        return Err("clear did not confine deletion to the owned cache layer".to_string());
    }
    if !result.contains("Preserved the cache root and unrelated siblings") {
        return Err(format!(
            "clear did not disclose its bounded scope: {result}"
        ));
    }
    Ok(())
}

#[test]
fn clear_derives_every_producer_layer_and_preserves_unrelated_data() -> Result<(), String> {
    let root = temp_dir("all-layers");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    for &layer in crate::analysis::seam_cache::cache_layer_names() {
        let path = root.join(layer);
        fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        fs::write(path.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    }
    let unrelated = root.join("KEEP.txt");
    fs::write(&unrelated, b"user data").map_err(|error| error.to_string())?;

    let planned = build_clear_plan(&root)?.layers.len();
    clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let intact = root.is_dir()
        && unrelated.is_file()
        && crate::analysis::seam_cache::cache_layer_names()
            .iter()
            .all(|layer| !root.join(layer).exists());
    remove_base(&root)?;
    if planned != crate::analysis::seam_cache::cache_layer_names().len() {
        return Err(format!("cache plan omitted a producer layer: {planned}"));
    }
    if !intact {
        return Err("clear failed the producer-layer or unrelated-sibling boundary".into());
    }
    Ok(())
}

#[test]
fn default_suffix_does_not_bless_unrelated_siblings() -> Result<(), String> {
    let base = temp_dir("default-mixed");
    let root = base.join("target").join("ripr").join("cache");
    let layer = root.join("repo-seam-counts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let sentinel = root.join("KEEP.txt");
    fs::write(&sentinel, b"user data").map_err(|error| error.to_string())?;
    clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let safe = !layer.exists() && sentinel.is_file() && root.is_dir();
    remove_base(&base)?;
    if !safe {
        return Err("default cache suffix authorized whole-parent deletion".to_string());
    }
    Ok(())
}

#[test]
fn workspace_root_with_cache_child_is_not_deleted() -> Result<(), String> {
    let root = temp_dir("workspace-root-mixed");
    let layer = root.join("repo-seam-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let manifest = root.join("Cargo.toml");
    fs::write(&manifest, "[workspace]\n").map_err(|error| error.to_string())?;
    clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let safe = manifest.is_file() && root.is_dir() && !layer.exists();
    remove_base(&root)?;
    if !safe {
        return Err("cache clear deleted or damaged an injected workspace root".to_string());
    }
    Ok(())
}

#[test]
fn dedicated_default_and_relocated_roots_remain_clearable() -> Result<(), String> {
    let (base, default_root) = populated_cache_root("dedicated-default")?;
    clear_cache_dir(
        &default_root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let default_clear = default_root.is_dir() && !default_root.join("repo-seam-facts").exists();
    remove_base(&base)?;

    let relocated_base = temp_dir("dedicated-relocated");
    let relocated = relocated_base.join("cache-home");
    let layer = relocated.join("repo-corpus-fingerprint");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    clear_cache_dir(
        &relocated,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let relocated_clear = relocated.is_dir() && !layer.exists();
    remove_base(&relocated_base)?;
    if !default_clear || !relocated_clear {
        return Err("dedicated default or relocated cache was not clearable".to_string());
    }
    Ok(())
}

#[test]
fn incomplete_layer_status_fails_closed() -> Result<(), String> {
    let cache_dir = temp_dir("status-failure");
    for state in ["partial", "unavailable"] {
        let result = layer_from_status(
            &cache_dir,
            "repo-file-facts",
            cache_dir.join("repo-file-facts"),
            CacheStatus {
                state,
                total_size_bytes: 0,
                entry_count: 0,
                foreign_entry_count: 0,
                foreign_total_size_bytes: 0,
            },
        );
        if result
            .err()
            .is_none_or(|error| !error.contains(state) || !error.contains("no files were removed"))
        {
            return Err(format!("{state} layer inspection did not fail closed"));
        }
    }
    Ok(())
}

#[test]
fn status_counts_recognized_layers_and_discloses_foreign_entries_separately() -> Result<(), String>
{
    // #5987: status used to count every file under the cache root, so a
    // foreign note or stale-schema orphan made post-clear status report
    // entries that `cache clear` refuses to remove. The owned set must be
    // exactly clear's removal set; everything else is a separate
    // disclosure.
    let root = temp_dir("foreign-accounting");
    let layer = root.join("repo-file-facts").join("1.18");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("warm.json"), b"abcd").map_err(|error| error.to_string())?;
    fs::write(root.join("agent-notes.txt"), b"abc").map_err(|error| error.to_string())?;
    let unknown = root.join("unknown-layer");
    fs::create_dir_all(&unknown).map_err(|error| error.to_string())?;
    fs::write(unknown.join("junk.bin"), b"abcde").map_err(|error| error.to_string())?;

    let status = inspect_cache_root(&root);
    if status.state != "ok"
        || status.entry_count != 1
        || status.total_size_bytes != 4
        || status.foreign_entry_count != 2
        || status.foreign_total_size_bytes != 8
    {
        remove_base(&root)?;
        return Err(format!("owned/foreign split drifted: {status:?}"));
    }
    // Executable old-behavior control: the retained per-layer inspector
    // still attributes every regular file to its subject — exactly the
    // counting status used to publish for a whole cache root (#5987).
    let old_witness = inspect_cache_dir(&root);
    if old_witness.entry_count != 3 || old_witness.total_size_bytes != 12 {
        remove_base(&root)?;
        return Err(format!("old counting control drifted: {old_witness:?}"));
    }
    // The owned side is exactly clear's removal plan.
    let plan = build_clear_plan(&root)?;
    if plan.entry_count != 1 || plan.total_size_bytes != 4 {
        remove_base(&root)?;
        return Err(format!("clear plan disagrees with owned status: {plan:?}"));
    }

    // Post-clear shape: the owned layer is gone, foreign files remain.
    fs::remove_dir_all(root.join("repo-file-facts")).map_err(|error| error.to_string())?;
    let after = inspect_cache_root(&root);
    if after.entry_count != 0 || after.total_size_bytes != 0 {
        remove_base(&root)?;
        return Err(format!(
            "post-clear owned counts did not reach zero: {after:?}"
        ));
    }
    if after.foreign_entry_count != 2 || after.foreign_total_size_bytes != 8 {
        remove_base(&root)?;
        return Err(format!("post-clear foreign disclosure dropped: {after:?}"));
    }
    // Clear agrees there is nothing owned to remove and preserves the rest.
    let foreign_note = root.join("agent-notes.txt");
    let refused = clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let preserved = foreign_note.is_file() && unknown.join("junk.bin").is_file();
    remove_base(&root)?;
    match refused {
        Ok(message) => Err(format!(
            "clear removed or accepted foreign-only root: {message}"
        )),
        Err(error) if !error.contains("no independently recognized") => {
            Err(format!("unexpected foreign-only refusal: {error}"))
        }
        Err(_) if !preserved => Err("clear deleted foreign files".to_string()),
        Err(_) => Ok(()),
    }
}

#[test]
fn impostor_layer_file_counts_as_foreign_and_clear_refuses_it() -> Result<(), String> {
    // #6777 review (devin #2 / codex P2): a regular file wearing a
    // recognized layer name must not report as an owned entry — the clear
    // planner accepts named layers only as directories and removes
    // nothing in this state, so the file belongs on the preserved side.
    let root = temp_dir("impostor-layer");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(root.join("repo-file-facts"), b"abcd").map_err(|error| error.to_string())?;
    let layer = root.join("repo-seam-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;

    let status = inspect_cache_root(&root);
    if status.entry_count != 1
        || status.total_size_bytes != 2
        || status.foreign_entry_count != 1
        || status.foreign_total_size_bytes != 4
    {
        remove_base(&root)?;
        return Err(format!("impostor file was not foreign: {status:?}"));
    }
    // Clear refuses the non-directory layer entirely and preserves both.
    let refused = clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let preserved = root.join("repo-file-facts").is_file() && layer.join("entry.json").is_file();
    remove_base(&root)?;
    match refused {
        Ok(message) => Err(format!("clear accepted an impostor layer file: {message}")),
        Err(error) if !error.contains("not a directory") => {
            Err(format!("unexpected impostor refusal: {error}"))
        }
        Err(_) if !preserved => Err("clear deleted files beside an impostor layer".to_string()),
        Err(_) => Ok(()),
    }
}

#[test]
fn status_render_discloses_foreign_and_alias_fields() -> Result<(), String> {
    let status = CacheStatus {
        state: "ok",
        total_size_bytes: 4,
        entry_count: 1,
        foreign_entry_count: 2,
        foreign_total_size_bytes: 8,
    };
    let cache_dir = Path::new("target/ripr/cache");
    let human = render_status(cache_dir, None, &status, Reclaimable::default(), false)?;
    if !human.contains("Unrecognized: 2 file(s) (8 bytes)") || !human.contains("preserves them") {
        return Err(format!(
            "human output omitted the foreign disclosure: {human}"
        ));
    }
    let owned_only = CacheStatus {
        state: "ok",
        total_size_bytes: 4,
        entry_count: 1,
        foreign_entry_count: 0,
        foreign_total_size_bytes: 0,
    };
    let plain = render_status(cache_dir, None, &owned_only, Reclaimable::default(), false)?;
    if plain.contains("Unrecognized") {
        return Err(format!(
            "zero foreign files must not add a disclosure: {plain}"
        ));
    }
    let json = render_status(cache_dir, None, &status, Reclaimable::default(), true)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| error.to_string())?;
    if value
        .get("foreign_entry_count")
        .and_then(serde_json::Value::as_u64)
        != Some(2)
        || value
            .get("foreign_total_size_bytes")
            .and_then(serde_json::Value::as_u64)
            != Some(8)
        || value
            .get("via_symlink")
            .and_then(serde_json::Value::as_bool)
            != Some(false)
        || value.get("real_cache_dir").map(serde_json::Value::is_null) != Some(true)
    {
        return Err(format!("JSON status fields drifted: {json}"));
    }
    let alias_real = Path::new("resolved-cache-target");
    let aliased = render_status(
        cache_dir,
        Some(alias_real),
        &owned_only,
        Reclaimable::default(),
        true,
    )?;
    let alias_value: serde_json::Value =
        serde_json::from_str(&aliased).map_err(|error| error.to_string())?;
    if alias_value
        .get("via_symlink")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
        || alias_value
            .get("real_cache_dir")
            .and_then(serde_json::Value::as_str)
            != Some("resolved-cache-target")
    {
        return Err(format!("alias disclosure drifted: {aliased}"));
    }
    let aliased_human = render_status(
        cache_dir,
        Some(alias_real),
        &owned_only,
        Reclaimable::default(),
        false,
    )?;
    if !aliased_human.contains("Real dir: resolved-cache-target") {
        return Err(format!("human alias disclosure drifted: {aliased_human}"));
    }
    Ok(())
}

/// #7388: a failed layer removal used to interpolate `Path::display()` of
/// the canonicalized layer path, leaking the verbatim `\\?\` spelling on
/// the error path while the same command's `Cache dir:` header renders
/// the plain forward-slash form (#7326). The failure text now routes
/// through the shared human renderer on every host that produces
/// verbatim prefixes; Unix keeps the text unchanged.
#[test]
fn layer_removal_failure_message_strips_windows_verbatim_prefix() -> Result<(), String> {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shape is assembled from parts.
    let drive = "F:";
    let verbatim = format!(r"\\?\{drive}\tmp\ripr-audit-scratch\target\ripr\cache\repo-file-facts");
    let layer_path = Path::new(&verbatim);
    let error = std::io::Error::from(std::io::ErrorKind::Other);
    let windows = layer_removal_failure_message(layer_path, &error, true);
    let expected_path = format!("{drive}/tmp/ripr-audit-scratch/target/ripr/cache/repo-file-facts");
    if !windows.contains(&format!(
        "failed to remove ripr cache layer {expected_path}:"
    )) {
        return Err(format!(
            "windows failure message leaked the verbatim spelling: {windows}"
        ));
    }
    if windows.contains(r"\\?\") || windows.contains('\\') {
        return Err(format!(
            "windows failure message must use plain forward-slash spelling: {windows}"
        ));
    }
    if !windows.contains("the cache root and unrelated siblings were preserved") {
        return Err(format!(
            "failure message dropped the preservation disclosure: {windows}"
        ));
    }
    let unix = layer_removal_failure_message(layer_path, &error, false);
    if !unix.contains(&format!("failed to remove ripr cache layer {verbatim}:")) {
        return Err(format!(
            "unix failure message must keep verbatim text as a filename: {unix}"
        ));
    }
    Ok(())
}

/// Create a directory alias: a Windows junction (`mklink /J`, no
/// privilege required) or a Unix symlink. Returns `false` when aliases
/// are unavailable on this host so the caller can skip without a false
/// pass (same shape as the workspace-inventory alias pin).
fn create_filesystem_alias(target: &Path, link: &Path) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let outcome = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map_err(|error| error.to_string())?;
        if outcome.status.success() {
            Ok(true)
        } else {
            eprintln!(
                "skipping alias test: mklink /J unavailable: {}",
                String::from_utf8_lossy(&outcome.stderr)
            );
            Ok(false)
        }
    }
    #[cfg(unix)]
    {
        match std::os::unix::fs::symlink(target, link) {
            Ok(()) => Ok(true),
            Err(error) => {
                eprintln!("skipping alias test: symlink unavailable: {error}");
                Ok(false)
            }
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, link);
        eprintln!("skipping alias test: no filesystem alias support");
        Ok(false)
    }
}

#[test]
fn cache_in_use_through_alias_reports_real_directory_and_clear_names_it() -> Result<(), String> {
    // #5989: through a junction/symlink RIPR_CACHE_DIR, check reads and
    // writes the cache while status used to report unavailable with zero
    // entries. Status must resolve the alias to the directory actually in
    // use; clear keeps its deliberate fail-closed refusal but names the
    // real path it protects.
    let base = temp_dir("alias-status");
    let real = base.join("real-cache");
    let layer = real.join("repo-file-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let alias = base.join("cache-alias");
    if !create_filesystem_alias(&real, &alias)? {
        remove_base(&base)?;
        return Ok(());
    }

    let (inspect_dir, real_dir) = resolve_status_base(&alias);
    let status = inspect_cache_root(&inspect_dir);
    let resolved_real = fs::canonicalize(&real).map_err(|error| error.to_string())?;
    // Executable old-behavior control: the un-resolved inspection status
    // used to publish is still the strict per-layer classifier — it keeps
    // reporting the alias itself as unavailable (#5989).
    let old_witness = inspect_cache_dir(&alias);
    if old_witness.state != "unavailable" || old_witness.entry_count != 0 {
        remove_base(&base)?;
        return Err(format!("old unavailable control drifted: {old_witness:?}"));
    }
    if status.state != "ok" || status.entry_count != 1 || status.total_size_bytes != 2 {
        remove_base(&base)?;
        return Err(format!("alias status stayed dishonest: {status:?}"));
    }
    if real_dir.as_deref() != Some(resolved_real.as_path()) {
        remove_base(&base)?;
        return Err(format!(
            "alias resolution did not name the real directory: {real_dir:?}"
        ));
    }
    let rendered = render_status(
        &alias,
        real_dir.as_deref(),
        &status,
        Reclaimable::default(),
        true,
    )?;
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    if value
        .get("via_symlink")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        remove_base(&base)?;
        return Err(format!("alias render omitted via_symlink: {rendered}"));
    }

    // Clear keeps refusing the alias, now naming the real directory.
    let refused = clear_cache_dir(
        &alias,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let real_display =
        output::path::human_path_text(&resolved_real.to_string_lossy(), cfg!(windows));
    match &refused {
        Ok(message) => {
            remove_base(&base)?;
            return Err(format!("clear followed the alias: {message}"));
        }
        Err(error)
            if !error.contains("symlink")
                || !error.contains(&real_display)
                || !error.contains("no files were removed") =>
        {
            remove_base(&base)?;
            return Err(format!(
                "clear refusal did not name the real path {real_display}: {error}"
            ));
        }
        Err(_) => {}
    }
    if !layer.join("entry.json").is_file() {
        remove_base(&base)?;
        return Err("clear deleted cache contents through the alias".to_string());
    }

    // The real path stays clearable, matching the disclosed route.
    clear_cache_dir(
        &resolved_real,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    )?;
    let cleared = !layer.exists() && real.is_dir();
    remove_base(&base)?;
    if !cleared {
        return Err("the disclosed real path was not clearable".to_string());
    }
    Ok(())
}

#[test]
fn cache_below_an_alias_ancestor_discloses_the_resolution() -> Result<(), String> {
    // #6777 review (devin #3): with RIPR_CACHE_DIR below a symlinked
    // ANCESTOR, status counts the in-use cache either way, and the alias
    // disclosure must still fire — this is exactly the layout where clear
    // refuses with a symlinked-ancestor error naming the alias component.
    let base = temp_dir("alias-ancestor");
    let real_parent = base.join("real-parent");
    let cache = real_parent.join("ripr-cache");
    let layer = cache.join("repo-file-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let alias_parent = base.join("alias-parent");
    if !create_filesystem_alias(&real_parent, &alias_parent)? {
        remove_base(&base)?;
        return Ok(());
    }
    let through_alias = alias_parent.join("ripr-cache");

    let (inspect_dir, real_dir) = resolve_status_base(&through_alias);
    let status = inspect_cache_root(&inspect_dir);
    let resolved_real = fs::canonicalize(&cache).map_err(|error| error.to_string())?;
    let safe = status.state == "ok"
        && status.entry_count == 1
        && real_dir.as_deref() == Some(resolved_real.as_path());
    // Clear keeps refusing through the alias ancestor, naming the alias
    // component; the disclosed real path stays clearable.
    let refused = clear_cache_dir(
        &through_alias,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let preserved = layer.join("entry.json").is_file();
    remove_base(&base)?;
    if !safe {
        return Err(format!(
            "ancestor-alias status did not resolve to {resolved_real:?}: {status:?} / {real_dir:?}"
        ));
    }
    match refused {
        Ok(message) => Err(format!("clear followed the alias ancestor: {message}")),
        Err(error) if !error.contains("symlink") => {
            Err(format!("ancestor-alias refusal drifted: {error}"))
        }
        Err(_) if !preserved => Err("clear deleted through the alias ancestor".to_string()),
        Err(_) => Ok(()),
    }
}

#[cfg(unix)]
#[test]
fn symlinked_layer_and_ancestor_fail_closed() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let base = temp_dir("symlink-boundary");
    let root = base.join("root");
    let target = base.join("target-layer");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
    let sentinel = target.join("KEEP.txt");
    fs::write(&sentinel, b"user data").map_err(|error| error.to_string())?;
    symlink(&target, root.join("repo-file-facts")).map_err(|error| error.to_string())?;
    let layer_result = clear_cache_dir(
        &root,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    if layer_result.is_ok() || !sentinel.is_file() {
        remove_base(&base)?;
        return Err("symlinked cache layer was accepted or followed".to_string());
    }

    let real_parent = base.join("real-parent");
    let real_root = real_parent.join("cache-root");
    let real_layer = real_root.join("repo-seam-facts");
    fs::create_dir_all(&real_layer).map_err(|error| error.to_string())?;
    fs::write(real_layer.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let real_sentinel = real_root.join("KEEP.txt");
    fs::write(&real_sentinel, b"user data").map_err(|error| error.to_string())?;
    let alias = base.join("alias-parent");
    symlink(&real_parent, &alias).map_err(|error| error.to_string())?;
    let ancestor_result = clear_cache_dir(
        &alias.join("cache-root"),
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let safe = ancestor_result.is_err()
        && real_sentinel.is_file()
        && real_layer.join("entry.json").is_file();
    remove_base(&base)?;
    if !safe {
        return Err("symlinked cache ancestor was accepted or followed".to_string());
    }
    Ok(())
}

#[test]
fn missing_and_empty_roots_report_no_removal() -> Result<(), String> {
    let missing = temp_dir("missing-clear");
    let missing_message = clear_cache_dir(&missing, ClearOptions::default())?;
    if !missing_message.contains("removed nothing") {
        return Err(format!(
            "unexpected missing-cache report: {missing_message}"
        ));
    }

    let empty = temp_dir("empty-clear");
    fs::create_dir_all(&empty).map_err(|error| error.to_string())?;
    let empty_message = clear_cache_dir(&empty, ClearOptions::default())?;
    let persisted = empty.is_dir();
    remove_base(&empty)?;
    if !persisted || !empty_message.contains("holds no entries") {
        return Err(format!("unexpected empty-cache behavior: {empty_message}"));
    }
    Ok(())
}

#[test]
fn run_help_and_subcommand_routing_are_non_destructive() -> Result<(), String> {
    run(&["--help".to_string()])?;
    run(&["-h".to_string()])?;
    run(&["clear".to_string(), "--help".to_string()])?;
    run(&[])?;
    if run(&["show".to_string()]).is_ok() {
        return Err("unknown cache subcommand unexpectedly passed".to_string());
    }
    Ok(())
}

#[test]
fn unknown_cache_subcommand_suggests_status_for_stat() {
    assert_eq!(
        run(&["stat".to_string()]),
        Err(
            "unknown cache subcommand \"stat\". Did you mean `status`? Accepted: status, export, clear."
                .to_string()
        )
    );
}

#[test]
fn help_is_positional_free_for_status_and_clear() -> Result<(), String> {
    // #5024: help used to be recognized only as the sole argument, so
    // `ripr cache status --json --help` failed with a self-referential
    // "Run `ripr cache status --help`" error instead of printing help.
    run(&[
        "status".to_string(),
        "--json".to_string(),
        "--help".to_string(),
    ])?;
    run(&[
        "status".to_string(),
        "--help".to_string(),
        "--json".to_string(),
    ])?;
    run(&["status".to_string(), "-h".to_string(), "--json".to_string()])?;
    run(&[
        "clear".to_string(),
        "--dry-run".to_string(),
        "--help".to_string(),
    ])?;
    run(&[
        "clear".to_string(),
        "--help".to_string(),
        "--force".to_string(),
    ])?;
    run(&["clear".to_string(), "-h".to_string()])?;
    // `ripr cache --help <anything>`: help wins at the family level,
    // matching the sibling command families.
    run(&["--help".to_string(), "status".to_string()])?;
    run(&["-h".to_string(), "clear".to_string()])?;
    // Family help also wins over an unrecognized trailing token.
    run(&["--help".to_string(), "unknown".to_string()])?;
    run(&["-h".to_string(), "unknown".to_string()])?;
    Ok(())
}

/// #20771: parallel layer removal must not fail when another caller deletes
/// the same layer first (`NotFound` is already removed).
#[test]
fn concurrent_layer_removal_succeeds_when_layers_race() -> Result<(), String> {
    let (base, cache_dir) = populated_multi_layer_cache("concurrent-clear-20771")?;
    let plan = build_clear_plan(&cache_dir)?;
    let start = Arc::new(Barrier::new(2));
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let cache = cache_dir.clone();
            let plan = plan.clone();
            let start = Arc::clone(&start);
            handles.push(scope.spawn(move || {
                start.wait();
                remove_owned_layers_for_host(&cache, &plan, cfg!(windows))
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|panic| format!("layer removal thread panicked: {panic:?}"))??;
        }
        Ok::<(), String>(())
    })?;
    let sibling = cache_dir.join("sibling-preserved.txt");
    if !sibling.is_file() {
        remove_base(&base)?;
        return Err("unrelated sibling was removed during concurrent removal".to_string());
    }
    remove_base(&base)?;
    Ok(())
}

/// Windows refuses a file that another process is deleting. A short refusal is
/// waited out there; a lasting one, and any on another host, is reported.
#[test]
fn a_short_removal_refusal_is_waited_out_on_windows() {
    let refused_times = |windows: bool, times: usize| {
        let mut calls = 0;
        let result = remove_layer(windows, || {
            calls += 1;
            if calls <= times {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        });
        (result.map_err(|error| error.kind()), calls)
    };
    let refused = Err(std::io::ErrorKind::PermissionDenied);
    assert_eq!(refused_times(true, 2), (Ok(()), 3));
    assert_eq!(
        refused_times(true, usize::MAX),
        (refused, REMOVAL_RETRIES + 1)
    );
    assert_eq!(refused_times(false, 2), (refused, 1));
}

/// `target/ripr/cache` with only foreign content stays fail-closed for clear,
/// including under `--force` (#20771 review).
#[test]
fn clear_refuses_foreign_only_under_canonical_cache_path() -> Result<(), String> {
    let base = temp_dir("foreign-canonical-layout");
    let cache_dir = base.join("target").join("ripr").join("cache");
    let mine = cache_dir.join("mine");
    fs::create_dir_all(&mine).map_err(|error| error.to_string())?;
    fs::write(mine.join("notes.txt"), b"user data").map_err(|error| error.to_string())?;
    let dry = clear_cache_dir(
        &cache_dir,
        ClearOptions {
            dry_run: true,
            force: false,
        },
    );
    let force = clear_cache_dir(
        &cache_dir,
        ClearOptions {
            dry_run: false,
            force: true,
        },
    );
    let preserved = mine.join("notes.txt").is_file();
    remove_base(&base)?;
    for (label, result) in [("dry-run", dry), ("--force", force)] {
        match result {
            Ok(message) => {
                return Err(format!(
                    "{label} accepted foreign-only canonical cache: {message}"
                ));
            }
            Err(error) if !error.contains("no independently recognized") => {
                return Err(format!("unexpected {label} refusal: {error}"));
            }
            Err(_) => {}
        }
    }
    if !preserved {
        return Err("clear deleted foreign files under canonical cache path".to_string());
    }
    Ok(())
}

#[test]
fn verify_layer_before_delete_treats_missing_layer_as_already_removed() -> Result<(), String> {
    let (base, cache_dir) = populated_cache_root("verify-missing-layer")?;
    let plan = build_clear_plan(&cache_dir)?;
    let layer = plan
        .layers
        .first()
        .ok_or_else(|| "expected a layer in the clear plan".to_string())?;
    fs::remove_dir_all(&layer.path).map_err(|error| error.to_string())?;
    verify_layer_before_delete(&cache_dir, layer)?;
    remove_base(&base)?;
    Ok(())
}

#[test]
fn remove_owned_layers_treats_missing_directory_as_already_removed() -> Result<(), String> {
    let (base, cache_dir) = populated_multi_layer_cache("remove-missing-layers")?;
    let plan = build_clear_plan(&cache_dir)?;
    for layer in &plan.layers {
        fs::remove_dir_all(&layer.path).map_err(|error| error.to_string())?;
    }
    remove_owned_layers_for_host(&cache_dir, &plan, false)?;
    remove_base(&base)?;
    Ok(())
}

#[test]
fn inspect_cache_dir_treats_vanished_entries_as_ok_not_partial() -> Result<(), String> {
    let root = temp_dir("vanished-entry-inspection");
    let layer = root.join("repo-seam-facts");
    fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
    fs::write(layer.join("keep.json"), b"{}").map_err(|error| error.to_string())?;
    let gone = layer.join("gone.json");
    fs::write(&gone, b"{}").map_err(|error| error.to_string())?;
    fs::remove_file(&gone).map_err(|error| error.to_string())?;
    let status = inspect_cache_dir(&layer);
    if status.state != "ok" {
        remove_base(&root)?;
        return Err(format!(
            "vanished entry made layer inspection {status:?} instead of ok"
        ));
    }
    let plan = build_clear_plan(&root)?;
    if plan.layers.is_empty() {
        remove_base(&root)?;
        return Err("clear plan omitted a layer after a vanished entry".to_string());
    }
    remove_base(&root)?;
    Ok(())
}

/// Safety control: `NotFound` tolerance must not admit symlinked layers.
#[cfg(unix)]
#[test]
fn verify_layer_before_delete_still_refuses_symlink_layer() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let base = temp_dir("verify-symlink-layer");
    let cache_dir = base.join("cache");
    fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let target = base.join("real-layer");
    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
    fs::write(target.join("entry.json"), b"{}").map_err(|error| error.to_string())?;
    let layer_path = cache_dir.join("repo-seam-facts");
    symlink(&target, &layer_path).map_err(|error| error.to_string())?;
    let layer = CacheLayerPlan {
        name: "repo-seam-facts",
        path: layer_path,
        total_size_bytes: 2,
        entry_count: 1,
    };
    let refused = verify_layer_before_delete(&cache_dir, &layer);
    remove_base(&base)?;
    match refused {
        Err(error) if error.contains("symlink") => Ok(()),
        other => Err(format!("expected symlink refusal, got {other:?}")),
    }
}
