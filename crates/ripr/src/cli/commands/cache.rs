use crate::analysis::seam_cache::{
    CACHE_DIR_ENV, CACHE_LAYER_NAMES, CacheStatus, Reclaimable, cache_base_dir_from_env,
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

fn build_clear_plan(cache_dir: &Path) -> Result<ClearPlan, String> {
    let mut plan = ClearPlan::default();
    for &marker in CACHE_LAYER_NAMES {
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
                reject_symlinked_ancestor(&layer_path)?;
                let status = inspect_cache_dir(&layer_path);
                let layer = layer_from_status(cache_dir, marker, layer_path, status)?;
                plan.total_size_bytes =
                    plan.total_size_bytes.saturating_add(layer.total_size_bytes);
                plan.entry_count = plan.entry_count.saturating_add(layer.entry_count);
                plan.layers.push(layer);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "failed to inspect cache layer {}: {error}; no files were removed; check permissions on that path, then rerun",
                    layer_path.display()
                ));
            }
        }
    }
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
        std::fs::remove_dir_all(&layer.path)
            .map_err(|error| layer_removal_failure_message(&layer.path, &error, windows))?;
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
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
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
                exported.entry_count, 3,
                "one current classified entry, one current compact entry (#12506 dual \
                 publication), and one current file fact, independent of history"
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
            3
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
            3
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
                    "cache status --root requires a path; pass the path right after --root"
                        .to_string()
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
                Err(
                    "cache clear --root requires a path; pass the path right after --root"
                        .to_string()
                ),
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
            Err(
                "unknown cache status argument \"ws\". Run `ripr cache status --help`.".to_string()
            )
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
        for &layer in CACHE_LAYER_NAMES {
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
            && CACHE_LAYER_NAMES
                .iter()
                .all(|layer| !root.join(layer).exists());
        remove_base(&root)?;
        if planned != CACHE_LAYER_NAMES.len() {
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
            if result.err().is_none_or(|error| {
                !error.contains(state) || !error.contains("no files were removed")
            }) {
                return Err(format!("{state} layer inspection did not fail closed"));
            }
        }
        Ok(())
    }

    #[test]
    fn status_counts_recognized_layers_and_discloses_foreign_entries_separately()
    -> Result<(), String> {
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
        let preserved =
            root.join("repo-file-facts").is_file() && layer.join("entry.json").is_file();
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
        if !human.contains("Unrecognized: 2 file(s) (8 bytes)") || !human.contains("preserves them")
        {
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
        let verbatim =
            format!(r"\\?\{drive}\tmp\ripr-audit-scratch\target\ripr\cache\repo-file-facts");
        let layer_path = Path::new(&verbatim);
        let error = std::io::Error::from(std::io::ErrorKind::Other);
        let windows = layer_removal_failure_message(layer_path, &error, true);
        let expected_path =
            format!("{drive}/tmp/ripr-audit-scratch/target/ripr/cache/repo-file-facts");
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
    fn cache_in_use_through_alias_reports_real_directory_and_clear_names_it() -> Result<(), String>
    {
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
}
