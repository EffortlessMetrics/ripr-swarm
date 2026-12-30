use crate::analysis::seam_cache::{
    CACHE_DIR_ENV, CacheStatus, Reclaimable, cache_base_dir_from_env, cache_layer_names,
    file_fact_reclaimable, inspect_cache_dir, inspect_cache_root,
};
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use serde_json::json;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

const CACHE_STATUS_SCHEMA_VERSION: &str = "0.3";

const CACHE_USAGE: &str = "Inspect, export or clear the disposable analysis cache.\n\nUsage:\n  ripr cache status [--root PATH] [--json]\n  ripr cache export [--root PATH] --out NEW_DIRECTORY\n  ripr cache clear [--root PATH] [--dry-run] [--force]";

pub(in crate::cli) const CACHE_EXPORT_HELP: &str = r#"Copy a validated current-input cache snapshot without historical generations.

Usage: ripr cache export [--root PATH] --out NEW_DIRECTORY

Copy a qualified current-input cache snapshot, excluding historical keys,
unreferenced shards, fingerprint mappings and staging files. The live cache
is never changed. Run `ripr check --format repo-exposure-summary-json`
first (same --root).

  --root PATH   Analyzed root, preserving the spelling supplied to check.
                Default: the same implicit workspace resolution as check.
  --out PATH    New cache directory; its parent must already exist.

Success prints JSON with entry counts and logical_file_bytes (encoded file
lengths, not allocated filesystem bytes). Restore the completed directory as
RIPR_CACHE_DIR for the same workspace path, analyzer build and input identity.
Missing optional file facts are counted; corrupt present entries refuse export.
Require exit zero before using or publishing the output. On failure, incomplete
owned output is retained and named. Existing destinations, cache overlap and
linked paths are refused. Concurrent hostile directory replacement is outside
this cooperative-filesystem contract. No live-cache history is deleted.
"#;
/// Help body for `ripr cache status`. Also the flag source for unknown-argument
/// suggestions, so `--json` has to appear as an option-list line, not only
/// inside the usage brackets.
pub(in crate::cli) const CACHE_STATUS_HELP: &str = r#"Show cache occupancy and entry health.

Usage: ripr cache status [--root PATH] [--json]

Report the resolved analysis cache directory (RIPR_CACHE_DIR when set,
otherwise target/ripr/cache under the Cargo workspace root).

  --root PATH   Analyzed root, as passed to `ripr check --root PATH`. Selects
                <PATH>/target/ripr/cache regardless of the current directory.
                RIPR_CACHE_DIR still wins when set. Default: the workspace
                root resolved from the current directory.
  --json    Print machine-readable status JSON. Its `schema_version` is the
            version of this status report, not of the on-disk cache layers
            (those carry their own version in their directory names).

`reclaimable_entry_count` and `reclaimable_size_bytes` count the per-file
fact entries (Rust, TypeScript, Python) that the next run writing facts to a
usable cache removes: entries from older cache schemas, and entries from
other ripr builds other than the two most recently used and any that served
a cache hit in the last 7 days. Kept entries, including any newer cache schema an editor server
on another ripr version still reads, are not counted. They are a subset of
the recognized-layer totals.

`entry_count` and `total_size_bytes` count only the recognized ripr cache
layer directories, the same set `ripr cache clear` removes; files anywhere
else under the cache root — including a regular file wearing a layer name —
are reported separately as unrecognized entries and are always preserved by
clear. A cache path reached through a symlink or junction (leaf or ancestor)
is resolved to the real directory (via_symlink/real_cache_dir), matching
what `ripr check` reads and writes.

The cache is disposable: deleting it only costs a slower next run. Use
`ripr cache clear` to remove it.
"#;
/// Help body for `ripr cache clear`. Also the flag source for unknown-argument
/// suggestions; keep accepted flags on option-list lines.
pub(in crate::cli) const CACHE_CLEAR_HELP: &str = r#"Evict ripr cache entries.

Usage: ripr cache clear [--root PATH] [--dry-run] [--force]

Removes only recognized ripr cache layers under the resolved cache directory
(RIPR_CACHE_DIR when set, otherwise target/ripr/cache under the Cargo workspace
root). The cache root and unrelated sibling files or directories are preserved.

  --root PATH Analyzed root, as passed to `ripr check --root PATH`. Selects
              <PATH>/target/ripr/cache regardless of the current directory.
              RIPR_CACHE_DIR still wins when set.
  --dry-run   Report what would be removed and remove nothing.
  --force     Required to remove cache layers that hold entries.
"#;

/// Whether the resolved cache root exists on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CacheRoot {
    Missing,
    Present,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ClearOptions {
    dry_run: bool,
    force: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CacheLayerPlan {
    name: &'static str,
    path: PathBuf,
    total_size_bytes: u64,
    entry_count: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ClearPlan {
    layers: Vec<CacheLayerPlan>,
    total_size_bytes: u64,
    entry_count: usize,
    /// Set when planning observed a recognized layer and then `NotFound`, for
    /// example because a concurrent clear removed it mid-plan (#20771).
    saw_vanished_layer: bool,
    /// Every recognized layer marker was absent when planning started (#20771).
    all_recognized_layers_absent: bool,
}

/// Parse the shared `--root PATH` flag for `cache status` and `cache clear`
/// (#9503). Returns the root and the remaining arguments in order.
fn split_root_arg(
    command: &str,
    args: &[String],
) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut root = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--root" {
            let value = iter
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .ok_or_else(|| {
                    format!("{command} --root requires a path; pass the path right after --root")
                })?;
            // #9008/#10542: a conflicting repeat refuses with both values; an
            // identical repeat is absorbed for scripted double-root use.
            let reconciled = reconcile_root(
                root.as_deref().unwrap_or(Path::new(".")),
                root.is_some(),
                value,
                command,
            )?;
            root = Some(reconciled);
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((root, rest))
}

fn parse_status_args(args: &[String]) -> Result<(Option<PathBuf>, bool), String> {
    let (root, rest) = split_root_arg("cache status", args)?;
    let mut is_json = false;
    for arg in &rest {
        match arg.as_str() {
            "--json" => is_json = true,
            other => return Err(unknown_argument("cache status", other)),
        }
    }
    Ok((root, is_json))
}

fn cache_dir_for_root(
    workspace_root: &Path,
    env_value: Result<String, std::env::VarError>,
) -> PathBuf {
    cache_base_dir_from_env(workspace_root, env_value)
}

/// Resolve the cache directory for an explicit `--root` (#9503): the same
/// `<root>/target/ripr/cache` (or `RIPR_CACHE_DIR`) that `ripr check --root`
/// writes. Without an env override the root is canonicalized so the reported
/// directory is absolute and `cache clear` can act on it from any cwd.
fn cache_dir_for_explicit_root(
    root: &Path,
    env_value: Result<String, std::env::VarError>,
) -> Result<PathBuf, String> {
    let explicit_cache_dir = matches!(&env_value, Ok(value) if !value.trim().is_empty());
    // A --root that is not a directory is an error whether or not
    // RIPR_CACHE_DIR governs the cache location.
    if !std::fs::metadata(root).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(format!(
            "cache root {} is not an existing directory; pass an existing directory to `--root`",
            root.display()
        ));
    }
    // Keep the caller's spelling (made absolute, lexically) so a symlinked
    // root reaches the same alias refusal `check --root` and `clear` already
    // own; only a `..` spelling is resolved, since the clear boundary rejects
    // parent-directory components.
    let workspace_root = if explicit_cache_dir {
        root.to_path_buf()
    } else if root
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        std::fs::canonicalize(root)
            .map_err(|error| format!("resolve cache root {} failed: {error}; check that the path exists and you can read it, then rerun", root.display()))?
    } else {
        std::path::absolute(root)
            .map_err(|error| format!("resolve cache root {} failed: {error}; check that the path exists and you can read it, then rerun", root.display()))?
    };
    Ok(cache_dir_for_root(&workspace_root, env_value))
}

fn cache_dir_for_current_dir(
    current_dir: &Path,
    env_value: Result<String, std::env::VarError>,
) -> Result<PathBuf, String> {
    let explicit_cache_dir = matches!(&env_value, Ok(value) if !value.trim().is_empty());
    let workspace_root = if explicit_cache_dir {
        current_dir.to_path_buf()
    } else {
        let current_dir = std::fs::canonicalize(current_dir).map_err(|error| {
            format!(
                "resolve cache workspace root from {} failed: {error}; check that the current directory exists and you can read it, or pass `--root <dir>`",
                current_dir.display()
            )
        })?;
        super::check::resolve_project_root(&current_dir)
            .map_err(|error| {
                format!("{error}; set RIPR_CACHE_DIR to select the cache directory explicitly")
            })?
            .map_or(current_dir, |(root, _reason)| root)
    };
    Ok(cache_dir_for_root(&workspace_root, env_value))
}

/// Resolve a cache base that traverses a symlink or junction (as the leaf or
/// through any ancestor component) to its real directory for the read-only
/// status report (#5989, #6777 review). `ripr check` reads and writes the
/// cache through such an alias, so status must inspect the directory the
/// analysis actually uses instead of reporting `unavailable` for a cache in
/// active use — and the alias disclosure must fire for an ancestor alias too,
/// the layout where `cache clear` refuses with a symlinked-ancestor error.
/// Returns the directory to inspect and, when any component of the configured
/// path is a symlink and the path resolves, the real directory. A dangling
/// alias has no target to inspect; the configured path itself is returned and
/// the walk classifies it honestly.
fn resolve_status_base(cache_dir: &Path) -> (PathBuf, Option<PathBuf>) {
    let traverses_alias = cache_dir.ancestors().any(|component| {
        std::fs::symlink_metadata(component)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
    });
    if !traverses_alias {
        return (cache_dir.to_path_buf(), None);
    }
    match std::fs::canonicalize(cache_dir) {
        Ok(real) => (real.clone(), Some(real)),
        Err(_) => (cache_dir.to_path_buf(), None),
    }
}

/// Human `Cache dir:` header for `cache status` and `cache clear`. Routes
/// through the shared CLI path renderer so a Windows drive-letter verbatim
/// prefix is stripped the same way `ripr doctor` already shows this directory
/// (#7326). JSON status keeps [`Path::display`].
fn cache_dir_human_line(cache_dir: &Path) -> String {
    cache_dir_human_line_for_host(cache_dir, cfg!(windows))
}

fn cache_dir_human_line_for_host(cache_dir: &Path, windows: bool) -> String {
    format!(
        "Cache dir: {}",
        output::path::human_path_text(&cache_dir.to_string_lossy(), windows)
    )
}

/// Human `Real dir:` alias line for `cache status`. Same host-parameterised
/// renderer as [`cache_dir_human_line_for_host`]; JSON `real_cache_dir` keeps
/// [`Path::display`] (#7343).
fn real_dir_human_line_for_host(real_dir: &Path, windows: bool) -> String {
    format!(
        "Real dir: {} (inspected through the symlink/junction alias; \
         ripr check reads and writes the cache through it, while \
         `ripr cache clear` requires the real path)",
        output::path::human_path_text(&real_dir.to_string_lossy(), windows)
    )
}

fn render_status(
    cache_dir: &Path,
    real_dir: Option<&Path>,
    status: &CacheStatus,
    reclaimable: Reclaimable,
    is_json: bool,
) -> Result<String, String> {
    render_status_for_host(
        cache_dir,
        real_dir,
        status,
        reclaimable,
        is_json,
        cfg!(windows),
    )
}

fn render_status_for_host(
    cache_dir: &Path,
    real_dir: Option<&Path>,
    status: &CacheStatus,
    reclaimable: Reclaimable,
    is_json: bool,
    windows: bool,
) -> Result<String, String> {
    if is_json {
        // Machine identity keeps Path::display, including a Windows verbatim
        // prefix; human Cache dir (#7326) and Real dir (#7343) use human_path.
        let cache_dir_str = cache_dir.display().to_string();
        serde_json::to_string_pretty(&json!({
            "schema_version": CACHE_STATUS_SCHEMA_VERSION,
            "cache_dir": cache_dir_str,
            "real_cache_dir": real_dir.map(Path::display).map(|display| display.to_string()),
            "via_symlink": real_dir.is_some(),
            "status": status.state,
            "total_size_bytes": status.total_size_bytes,
            "entry_count": status.entry_count,
            "foreign_entry_count": status.foreign_entry_count,
            "foreign_total_size_bytes": status.foreign_total_size_bytes,
            "reclaimable_entry_count": reclaimable.entry_count,
            "reclaimable_size_bytes": reclaimable.size_bytes
        }))
        .map_err(|error| error.to_string())
    } else {
        let mut lines = vec![
            cache_dir_human_line_for_host(cache_dir, windows),
            format!("Status: {}", status.state),
            format!("Total size: {} bytes", status.total_size_bytes),
            format!("Entries: {}", status.entry_count),
        ];
        if let Some(real) = real_dir {
            lines.push(real_dir_human_line_for_host(real, windows));
        }
        if reclaimable.entry_count > 0 {
            lines.push(format!(
                "Reclaimable: {} bytes in {} file-fact entries from older cache schemas or \
                 unused ripr builds; the next cache write removes them",
                reclaimable.size_bytes, reclaimable.entry_count
            ));
        }
        if status.foreign_entry_count > 0 {
            lines.push(format!(
                "Unrecognized: {} file(s) ({} bytes) outside the recognized ripr cache layers; \
                 `ripr cache clear` preserves them",
                status.foreign_entry_count, status.foreign_total_size_bytes
            ));
        }
        Ok(lines.join("\n"))
    }
}

fn parse_clear_args(args: &[String]) -> Result<(Option<PathBuf>, ClearOptions), String> {
    let (root, rest) = split_root_arg("cache clear", args)?;
    let mut options = ClearOptions::default();
    for arg in &rest {
        match arg.as_str() {
            "--dry-run" => options.dry_run = true,
            "--force" => options.force = true,
            other => return Err(unknown_argument("cache clear", other)),
        }
    }
    Ok((root, options))
}

fn resolve_cache_dir(root: Option<&Path>) -> Result<PathBuf, String> {
    let env_value = std::env::var(CACHE_DIR_ENV);
    match root {
        Some(root) => cache_dir_for_explicit_root(root, env_value),
        None => {
            let current_dir = std::env::current_dir()
                .map_err(|error| format!("failed to get current dir: {error}; run from an existing directory, or pass `--root <dir>`"))?;
            cache_dir_for_current_dir(&current_dir, env_value)
        }
    }
}

fn normal_components(path: &Path) -> Vec<&OsStr> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect()
}

fn reject_symlinked_ancestor(cache_dir: &Path) -> Result<(), String> {
    for ancestor in cache_dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "refusing to clear {}: path component {} is a symlink; no files were removed; point {CACHE_DIR_ENV} at a path without symlinks",
                    cache_dir.display(),
                    ancestor.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "failed to inspect cache path component {}: {error}; no files were removed; check permissions on that path, then rerun",
                    ancestor.display()
                ));
            }
        }
    }
    Ok(())
}

/// Symlink-alias refusal detail (#7487). The real directory comes from
/// `canonicalize`, which spells a Windows drive path with the verbatim `\\?\`
/// prefix; the printed token uses the shared human renderer like `Cache dir:`.
fn symlink_refusal_detail(real: &Path, windows: bool) -> String {
    format!(
        "it is a symlink to {}; ripr check reads and writes the cache through \
         this alias, but clear requires the real directory path",
        output::path::human_path_text(&real.to_string_lossy(), windows)
    )
}

/// Reject any path `clear` must not delete before touching cache contents.
///
/// Empty, relative, traversing, near-root, non-directory, leaf-symlink, and
/// ancestor-symlink paths fail closed. `--force` never widens this boundary.
fn classify_cache_root(cache_dir: &Path) -> Result<CacheRoot, String> {
    let display = cache_dir.display();
    if cache_dir.as_os_str().is_empty() {
        return Err(format!(
            "refusing to clear an empty cache path; set {CACHE_DIR_ENV} to the cache directory or unset it"
        ));
    }
    if !cache_dir.is_absolute() {
        return Err(format!(
            "refusing to clear relative cache path {display}; set {CACHE_DIR_ENV} to an absolute path"
        ));
    }
    if cache_dir
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "refusing to clear {display}: it contains a `..` or `.` component; set \
             {CACHE_DIR_ENV} to an absolute cache path without parent-directory traversal"
        ));
    }
    if normal_components(cache_dir).len() < 2 {
        return Err(format!(
            "refusing to clear {display}: a cache root must sit at least two directories below the filesystem root; set {CACHE_DIR_ENV} to a deeper directory"
        ));
    }
    match std::fs::symlink_metadata(cache_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            // #5989: analysis and status resolve this alias and use the cache
            // behind it, so the refusal must name the real directory it
            // protects instead of a bare "it is a symlink".
            let resolved = std::fs::canonicalize(cache_dir)
                .map(|real| symlink_refusal_detail(&real, cfg!(windows)))
                .unwrap_or_else(|_| "it is a symlink, not a cache directory".to_string());
            Err(format!(
                "refusing to clear {display}: {resolved}; no files were removed; point {CACHE_DIR_ENV} at the real directory"
            ))
        }
        Ok(metadata) if metadata.is_dir() => {
            reject_symlinked_ancestor(cache_dir)?;
            Ok(CacheRoot::Present)
        }
        Ok(_) => Err(format!(
            "refusing to clear {display}: it is not a directory; set {CACHE_DIR_ENV} to a directory, or remove the file"
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(CacheRoot::Missing),
        Err(error) => Err(format!(
            "failed to inspect {display}: {error}; check the path exists and you can read it, then rerun"
        )),
    }
}

fn layer_from_status(
    cache_dir: &Path,
    name: &'static str,
    path: PathBuf,
    status: CacheStatus,
) -> Result<CacheLayerPlan, String> {
    if status.state != "ok" {
        return Err(format!(
            "refusing to clear {}: cache layer `{name}` inspection is {}; no files were removed; run `ripr cache status` to see what is wrong with that layer",
            cache_dir.display(),
            status.state
        ));
    }
    Ok(CacheLayerPlan {
        name,
        path,
        total_size_bytes: status.total_size_bytes,
        entry_count: status.entry_count,
    })
}

/// True when `cache_dir` ends in `target/ripr/cache`, the default layout under a
/// workspace root.
fn cache_dir_has_canonical_layout(cache_dir: &Path) -> bool {
    let components: Vec<_> = cache_dir.components().collect();
    if components.len() < 3 {
        return false;
    }
    let len = components.len();
    matches!(
        (
            components.get(len - 3),
            components.get(len - 2),
            components.get(len - 1)
        ),
        (
            Some(Component::Normal(target)),
            Some(Component::Normal(ripr)),
            Some(Component::Normal(cache))
        ) if *target == OsStr::new("target")
            && *ripr == OsStr::new("ripr")
            && *cache == OsStr::new("cache")
    )
}

fn build_clear_plan(cache_dir: &Path) -> Result<ClearPlan, String> {
    let mut plan = ClearPlan::default();
    let mut saw_present_layer = false;
    let mut saw_any_layer_marker = false;
    for &marker in cache_layer_names() {
        let layer_path = cache_dir.join(marker);
        match std::fs::symlink_metadata(&layer_path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "refusing to clear {}: recognized cache layer `{marker}` is a symlink; no files were removed; replace it with a real directory, then rerun",
                    cache_dir.display()
                ));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(format!(
                    "refusing to clear {}: recognized cache layer `{marker}` is not a directory; no files were removed; remove it or move it away, then rerun",
                    cache_dir.display()
                ));
            }
            Ok(_) => {
                saw_present_layer = true;
                saw_any_layer_marker = true;
                reject_symlinked_ancestor(&layer_path)?;
                let status = inspect_cache_dir(&layer_path);
                if status.state == "not_found" {
                    plan.saw_vanished_layer = true;
                    continue;
                }
                let layer = layer_from_status(cache_dir, marker, layer_path, status)?;
                plan.total_size_bytes =
                    plan.total_size_bytes.saturating_add(layer.total_size_bytes);
                plan.entry_count = plan.entry_count.saturating_add(layer.entry_count);
                plan.layers.push(layer);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if saw_present_layer {
                    plan.saw_vanished_layer = true;
                }
            }
            Err(error) => {
                return Err(format!(
                    "failed to inspect cache layer {}: {error}; no files were removed; check permissions on that path, then rerun",
                    layer_path.display()
                ));
            }
        }
    }
    plan.all_recognized_layers_absent = !saw_any_layer_marker;
    Ok(plan)
}

fn root_has_entries(cache_dir: &Path) -> Result<bool, String> {
    let mut entries = std::fs::read_dir(cache_dir).map_err(|error| {
        format!(
            "failed to inspect cache root {}: {error}; no files were removed; check permissions on that path, then rerun",
            cache_dir.display()
        )
    })?;
    entries
        .next()
        .transpose()
        .map(|entry| entry.is_some())
        .map_err(|error| {
            format!(
                "failed to inspect cache root {}: {error}; no files were removed; check permissions on that path, then rerun",
                cache_dir.display()
            )
        })
}

fn describe_entries(entry_count: usize, total_size_bytes: u64) -> String {
    // #7753: count-aware noun — "1 entry", never "1 entries".
    format!(
        "{} ({total_size_bytes} bytes)",
        crate::output::count_noun::count_noun(entry_count, "entry", "entries")
    )
}

fn describe_layers(plan: &ClearPlan) -> String {
    plan.layers
        .iter()
        .map(|layer| format!("`{}`", layer.name))
        .collect::<Vec<_>>()
        .join(", ")
}

fn layer_count_label(count: usize) -> String {
    if count == 1 {
        "1 ripr cache layer".to_string()
    } else {
        format!("{count} ripr cache layers")
    }
}

fn verify_layer_before_delete(cache_dir: &Path, layer: &CacheLayerPlan) -> Result<(), String> {
    match std::fs::symlink_metadata(&layer.path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!(
            "refusing to clear {}: cache layer `{}` became a symlink; no further files were removed; rerun once nothing else is writing the cache",
            cache_dir.display(),
            layer.name
        )),
        Ok(metadata) if metadata.is_dir() => reject_symlinked_ancestor(&layer.path),
        Ok(_) => Err(format!(
            "refusing to clear {}: cache layer `{}` is no longer a directory; no further files were removed; rerun once nothing else is writing the cache",
            cache_dir.display(),
            layer.name
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "refusing to clear {}: cache layer `{}` changed after inspection ({error}); no further files were removed; rerun once nothing else is writing the cache",
            cache_dir.display(),
            layer.name
        )),
    }
}

/// Failure text for a cache-layer removal that the OS refused (#7388). The
/// user meets this message exactly while recovering from an error, so the
/// layer path renders through the shared human renderer — the same plain
/// forward-slash spelling as the `Cache dir:` header in the same output —
/// instead of the verbatim `\\?\` canonicalized form that pastes poorly into
/// editors, other shells, and issue reports.
fn layer_removal_failure_message(
    layer_path: &Path,
    error: &std::io::Error,
    windows: bool,
) -> String {
    format!(
        "failed to remove ripr cache layer {}: {error}; the cache root and unrelated siblings were preserved",
        output::path::human_path_text(&layer_path.to_string_lossy(), windows)
    )
}

fn remove_owned_layers(cache_dir: &Path, plan: &ClearPlan) -> Result<(), String> {
    remove_owned_layers_for_host(cache_dir, plan, cfg!(windows))
}

fn remove_owned_layers_for_host(
    cache_dir: &Path,
    plan: &ClearPlan,
    windows: bool,
) -> Result<(), String> {
    for layer in &plan.layers {
        verify_layer_before_delete(cache_dir, layer)?;
    }
    for layer in &plan.layers {
        match std::fs::remove_dir_all(&layer.path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(layer_removal_failure_message(&layer.path, &error, windows));
            }
        }
    }
    Ok(())
}

/// Remove only independently recognized cache-layer children of `cache_dir`.
/// The configured parent is never recursively deleted, even when it ends in
/// `target/ripr/cache` or holds one valid layer.
fn clear_cache_dir(cache_dir: &Path, options: ClearOptions) -> Result<String, String> {
    let display = cache_dir.display();
    if classify_cache_root(cache_dir)? == CacheRoot::Missing {
        return Ok(format!("No cache directory at {display}; removed nothing."));
    }

    let plan = build_clear_plan(cache_dir)?;
    if plan.layers.is_empty() {
        if root_has_entries(cache_dir)? {
            // #20771: treat an empty plan as success when this pass observed a
            // recognized layer vanish mid-plan, or when every marker was already
            // gone under the canonical `target/ripr/cache` layout (late concurrent
            // clear). Arbitrary `RIPR_CACHE_DIR` paths without that layout stay
            // fail-closed so unknown-only roots are not blessed.
            if options.force
                && !options.dry_run
                && (plan.saw_vanished_layer
                    || (plan.all_recognized_layers_absent
                        && cache_dir_has_canonical_layout(cache_dir)))
            {
                return Ok(format!(
                    "Recognized cache layers at {display} hold no entries; removed nothing."
                ));
            }
            return Err(format!(
                "refusing to clear {display}: it contains no independently recognized ripr cache layers; \
                 the cache root and all files were preserved. Check {CACHE_DIR_ENV}."
            ));
        }
        return Ok(format!(
            "Cache at {display} holds no entries; removed nothing."
        ));
    }
    if plan.entry_count == 0 {
        return Ok(format!(
            "Recognized cache layers at {display} hold no entries; removed nothing."
        ));
    }

    let entries = describe_entries(plan.entry_count, plan.total_size_bytes);
    let layers = describe_layers(&plan);
    let layer_count = layer_count_label(plan.layers.len());
    if options.dry_run {
        return Ok(format!(
            "Dry run: would remove {entries} from {layer_count} under {display} ({layers}); \
             the cache root and unrelated siblings would remain; removed nothing."
        ));
    }
    if !options.force {
        return Err(format!(
            "refusing to clear {display}: {layer_count} ({layers}) hold {entries}. \
             Re-run with `--force` to remove only those layers, or `--dry-run` to preview."
        ));
    }

    remove_owned_layers(cache_dir, &plan)?;
    Ok(format!(
        "Removed {entries} from {layer_count} under {display} ({layers}). \
         Preserved the cache root and unrelated siblings."
    ))
}

fn run_status(args: &[String]) -> Result<(), String> {
    // Help is positional-free like every sibling command family (#5024):
    // `ripr cache status --json --help` prints this help and exits 0.
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", help::render_command_help(CACHE_STATUS_HELP, &[]));
        return Ok(());
    }

    let (root, is_json) = parse_status_args(args)?;
    // #15260: under `--json` an unusable `--root` is the shared refusal
    // document on stdout, like its sibling commands, not prose alone.
    let cache_dir = resolve_cache_dir(root.as_deref()).map_err(|message| {
        let token = root
            .as_deref()
            .map(|root| root.to_string_lossy().into_owned());
        crate::cli::usage_refusal::input_unusable(token.as_deref(), &message)
    })?;
    let (inspect_dir, real_dir) = resolve_status_base(&cache_dir);
    let status = inspect_cache_root(&inspect_dir);
    // Read separately from the status, so a cache created in between could
    // otherwise report reclaimable entries beside `not_found`; the schema
    // pins every count to 0 there.
    let reclaimable = if matches!(status.state, "not_found" | "unavailable") {
        Reclaimable::default()
    } else {
        file_fact_reclaimable(&inspect_dir)
    };
    println!(
        "{}",
        render_status(
            &cache_dir,
            real_dir.as_deref(),
            &status,
            reclaimable,
            is_json
        )?
    );
    if !is_json {
        let env_governs = std::env::var(CACHE_DIR_ENV).is_ok_and(|value| !value.trim().is_empty());
        eprintln!("{}", cleanup_hint(&cache_dir, root.as_deref(), env_governs));
    }

    Ok(())
}

/// Names the published cleanup command (#4383). `ripr cache clear` resolves
/// the same directory from the same working directory (or `--root`) and
/// `RIPR_CACHE_DIR`; `cargo xtask cache gc` is repository automation that
/// users of the published crate do not have.
///
/// The hint is conditional on whether `clear` would accept this root (#9503):
/// when `clear` would refuse (relative, symlinked, near-root, ...), the hint
/// carries the actual refusal reason instead of recommending a command that
/// fails.
fn cleanup_hint(cache_dir: &Path, root: Option<&Path>, env_governs: bool) -> String {
    // The nonmutating dry-run of the real clear path owns every refusal
    // (root shape, symlinks, unowned-only roots, impostor layers).
    let dry_run = ClearOptions {
        dry_run: true,
        force: false,
    };
    if let Err(reason) = clear_cache_dir(cache_dir, dry_run) {
        return format!(
            "The cache is disposable; ripr rebuilds it on the next run. `ripr cache clear` \
             would refuse to clear it: {}.",
            reason
                .trim_start_matches("refusing to clear ")
                .trim_end_matches('.')
        );
    }
    // RIPR_CACHE_DIR governs the location regardless of --root, so the printed
    // commands carry --root only when it actually selects the directory.
    let root_flag = match root {
        Some(root) if !env_governs => format!(
            " --root {}",
            crate::agent::loop_commands::shell_arg(&root.to_string_lossy())
        ),
        _ => String::new(),
    };
    format!(
        "The cache is disposable; ripr rebuilds it on the next run. To clear it, run \
         `ripr cache clear{root_flag} --dry-run` to preview, then `ripr cache clear{root_flag} --force`."
    )
}

fn run_clear(args: &[String]) -> Result<(), String> {
    // Help is positional-free like every sibling command family (#5024):
    // `ripr cache clear --dry-run --help` prints this help and exits 0.
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", help::render_command_help(CACHE_CLEAR_HELP, &[]));
        return Ok(());
    }

    let (root, options) = parse_clear_args(args)?;
    let cache_dir = resolve_cache_dir(root.as_deref())?;
    println!("{}", cache_dir_human_line(&cache_dir));
    println!("{}", clear_cache_dir(&cache_dir, options)?);

    Ok(())
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    // `ripr cache --help <anything>` prints the family usage (help wins,
    // matching siblings); subcommand-level argv keeps its own help handling
    // in `run_status`/`run_clear` (#5024).
    if matches!(args.first(), Some(arg) if arg == "--help" || arg == "-h") {
        println!(
            "{}",
            help::render_command_help(
                CACHE_USAGE,
                &["cache status", "cache export", "cache clear"]
            )
        );
        return Ok(());
    }

    let Some((subcommand, rest)) = args.split_first() else {
        println!(
            "{}",
            help::render_command_help(
                CACHE_USAGE,
                &["cache status", "cache export", "cache clear"]
            )
        );
        return Ok(());
    };

    match subcommand.as_str() {
        "status" => run_status(rest),
        "export" => run_export(rest),
        "clear" => run_clear(rest),
        other => Err(unknown_value(
            "cache subcommand",
            other,
            &["status", "export", "clear"],
        )),
    }
}

fn parse_export_args(args: &[String]) -> Result<(Option<PathBuf>, PathBuf), String> {
    let mut root = None;
    let mut output = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--root" {
            // #9008/#10542: a conflicting repeat refuses with both values;
            // an identical repeat is absorbed for scripted double-root use.
            let value = args
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .ok_or_else(|| {
                    "cache export --root requires a path; pass the path right after --root"
                        .to_string()
                })?;
            let reconciled = reconcile_root(
                root.as_deref().unwrap_or(Path::new(".")),
                root.is_some(),
                value,
                "cache export",
            )?;
            root = Some(reconciled);
            continue;
        }
        let slot = match arg.as_str() {
            "--out" => &mut output,
            other => return Err(unknown_argument("cache export", other)),
        };
        if slot.is_some() {
            return Err(format!("cache export repeats {arg}"));
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with("--"))
            .ok_or_else(|| {
                format!("cache export {arg} requires a path; pass the path right after {arg}")
            })?;
        *slot = Some(PathBuf::from(value));
    }
    Ok((
        root,
        output.ok_or("cache export requires --out NEW_DIRECTORY; pass a directory that does not exist yet and whose parent does, for example `ripr cache export --out ripr-cache-export`")?,
    ))
}

fn run_export(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", help::render_command_help(CACHE_EXPORT_HELP, &[]));
        return Ok(());
    }
    let (root, output) = parse_export_args(args)?;
    let root = match root {
        Some(root) => root,
        None => {
            let mut input = crate::app::CheckInput::default();
            super::check::resolve_implicit_workspace_root(&mut input)?;
            input.root
        }
    };
    let report = crate::analysis::seam_cache::export_current(&root, &output)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
    );
    Ok(())
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
