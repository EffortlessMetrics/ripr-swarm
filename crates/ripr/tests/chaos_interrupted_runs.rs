//! Built-binary chaos runs: terminated, corrupted, unwritable, full and concurrent
//! environments must never change the analysis result, leave a cache entry or
//! temporary file that a later run trusts, or turn a write failure into a
//! clean-looking exit.
//!
//! Every scenario compares against one cold reference run on the same
//! fixture, so a drift in result bytes, not just a crash, fails the test.
//!
//! The diff-mode `ripr check` fixture writes only the file-facts cache layer.
//! The `seam` tests (#17995) drive `ripr check --format repo-exposure-json`
//! (and `repo-exposure-summary-json`, which reads the same full family since #18294) over a repository-wide
//! fixture, asserting before any interruption that the seam-facts,
//! compact-classified and corpus-fingerprint layers exist, in both the
//! single-entry shape and the sharded-generation shape (a lowered shard
//! ceiling). The corrupt and concurrent/snapshot oracles touch every one of
//! those layers; the delay-based terminated sweep lands wherever its timing
//! falls; the publish-window kill targets the first publish of each layer
//! (for a sharded layer, its first shard). The corpus fingerprint is computed
//! only on Unix, so elsewhere its assertions and its window kill are skipped.
//! The compact manifest window is also targeted after all shards are written.
//! Not covered: a targeted kill between individual shard writes;
//! corrupting one file while the others stay intact; park/restore of a
//! competing single entry during a sharded publish, which no command line
//! reaches without a concurrent writer holding the single entry under the same
//! key (store unit tests own it); and the other layers (scoped-classified,
//! module-tree scans, TypeScript/Python facts).
//!
//! The delay-based termination sweeps cannot say where in a write the kill
//! landed (a 0 microsecond kill precedes any temporary file). The
//! publish-window sweeps below use the debug-build hook in `atomic_file`
//! (`RIPR_TEST_ATOMIC_PAUSE_AFTER_TEMP`, #17994): the child creates a marker
//! after its temporary file is complete and before the rename, the test kills
//! it on that marker, and a stranded `.ripr-atomic-*.tmp` proves the kill
//! landed in the publish window. Builds without debug assertions compile the
//! hook out, so those sweeps are debug-only.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CACHE_DIR_ENV: &str = "RIPR_CACHE_DIR";
/// The interrupted children are terminated at arbitrary points, including while an
/// instrumented process writes its coverage profile at exit. A terminated writer
/// leaves a truncated `.profraw` that makes `llvm-profdata merge` fail the whole
/// coverage run (#4978), so these children discard their profile. This keeps
/// these two tests from producing truncated profiles; other kill sites remain.
const TERMINATED_CHILD_PROFILE_ENV: &str = "LLVM_PROFILE_FILE";
const TERMINATED_CHILD_PROFILE: &str = "/dev/null";
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

const LIB_RS: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty >= 10 { price * qty * 9 / 10 } else { price * qty }\n}\n";
const TEST_RS: &str =
    "use fx::discount;\n#[test]\nfn small() {\n    assert!(discount(5, 2) > 0);\n}\n";
const MANIFEST: &str = "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
const DIFF_GE_12: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discount(price: u32, qty: u32) -> u32 {\n-    if qty >= 10 { price * qty * 9 / 10 } else { price * qty }\n+    if qty >= 12 { price * qty * 9 / 10 } else { price * qty }\n }\n";
const DIFF_GE_11: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discount(price: u32, qty: u32) -> u32 {\n-    if qty >= 10 { price * qty * 9 / 10 } else { price * qty }\n+    if qty >= 11 { price * qty * 9 / 10 } else { price * qty }\n }\n";

const FULL_SHARDED: &str = "repo-seam-facts-sharded";
const COMPACT_SHARDED: &str = "repo-compact-classified-seams-sharded";
const SHARD_BYTES_ENV: &str = "RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES";
/// Seam-inventory output formats the chaos runs drive: the classified walk
/// (writes seam-facts, compact-classified and fingerprint on a cold run) and
/// the summary (reads the full classified family since #18294; it no longer
/// touches the compact-classified layer).
const SEAM_FORMAT: &str = "repo-exposure-json";
const SEAM_SUMMARY_FORMAT: &str = "repo-exposure-summary-json";

/// How the seam layers are published. `Sharded` lowers the encoded shard
/// ceiling so the `new_seam` fixture's inventory is split across generation
/// shards behind a manifest (`store.rs` `publish_sharded_generation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeamMode {
    Single,
    Sharded,
}

impl SeamMode {
    const BOTH: [Self; 2] = [Self::Single, Self::Sharded];

    fn shard_bytes(self) -> Option<&'static str> {
        match self {
            Self::Single => None,
            Self::Sharded => Some("6000"),
        }
    }
}

type CacheFile = (PathBuf, Vec<u8>);
type CacheSnapshot = Vec<CacheFile>;
type Corruption = fn(&Path) -> std::io::Result<()>;

// Exact product binary or this developer-owned test executable only. No
// repository-provided executable or command enters this construction site.
fn owned_test_command(executable: &Path) -> Command {
    Command::new(executable)
}

struct Fixture {
    base: PathBuf,
    root: PathBuf,
    cache: PathBuf,
    preserve_on_drop: bool,
    cold_sharded: std::sync::OnceLock<ColdSharded>,
}

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        Self::with_lib(label, LIB_RS)
    }

    /// A fixture whose repository-wide seam inventory is large enough that a
    /// small shard ceiling splits it into several shards (#17995).
    fn new_seam(label: &str) -> Result<Self, String> {
        let mut lib = LIB_RS.to_string();
        for index in 1..=4 {
            lib.push_str(&format!(
                "pub fn f{index}(price: u32, qty: u32) -> u32 {{\n    if qty >= {} {{ price * qty * 9 / 10 }} else {{ price * qty }}\n}}\n",
                index + 10
            ));
        }
        Self::with_lib(label, &lib)
    }

    fn with_lib(label: &str, lib: &str) -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let sequence = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ripr-chaos-{label}-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        let root = base.join("fx");
        fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        write(&root.join("Cargo.toml"), MANIFEST)?;
        write(&root.join("src/lib.rs"), lib)?;
        write(&root.join("tests/discount.rs"), TEST_RS)?;
        write(&base.join("ge12.diff"), DIFF_GE_12)?;
        write(&base.join("ge11.diff"), DIFF_GE_11)?;
        Ok(Self {
            cache: base.join("cache"),
            base,
            root,
            preserve_on_drop: false,
            cold_sharded: std::sync::OnceLock::new(),
        })
    }

    fn command(&self, diff: &str, extra: &[&str]) -> Command {
        let mut command = owned_test_command(Path::new(env!("CARGO_BIN_EXE_ripr")));
        command
            .args(["check", "--root"])
            .arg(&self.root)
            .arg("--diff")
            .arg(self.base.join(diff))
            .args(["--format", "json"])
            .args(extra)
            .env(CACHE_DIR_ENV, &self.cache);
        command
    }

    fn run(&self, diff: &str, extra: &[&str]) -> Result<Output, String> {
        self.command(diff, extra)
            .output()
            .map_err(|error| format!("run ripr check: {error}"))
    }

    /// Run to completion, require success, and return the result bytes with
    /// this fixture's temporary directory masked, so results from different
    /// fixtures are comparable.
    fn result(&self, diff: &str) -> Result<Vec<u8>, String> {
        let output = self.run(diff, &[])?;
        if !output.status.success() {
            return Err(format!(
                "ripr check failed: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        self.masked(output.stdout)
    }

    /// Mask this fixture's temporary directory in result bytes.
    fn masked(&self, stdout: Vec<u8>) -> Result<Vec<u8>, String> {
        let text =
            String::from_utf8(stdout).map_err(|error| format!("result is not UTF-8: {error}"))?;
        // The result is JSON, so mask the fixture path as the serializer
        // spells it (escaped backslashes on Windows, escaped quotes or
        // control characters anywhere), then the portable forward-slash
        // spelling normalized emitters use (`root` and other `display_path`
        // fields), then any raw spelling.
        let base = self.base.display().to_string();
        let escaped = serde_json::to_string(&base).map_err(|error| error.to_string())?;
        let escaped = escaped
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(&escaped);
        let portable = base.replace('\\', "/");
        Ok(text
            .replace(escaped, "<fixture>")
            .replace(&portable, "<fixture>")
            .replace(&base, "<fixture>")
            .into_bytes())
    }

    /// `ripr check --format <format>` over the whole repository, the command
    /// that drives the seam inventory (#17995). It takes no diff, so the
    /// classified walk runs and writes the seam-facts, compact-classified and
    /// corpus-fingerprint layers beside the file-facts layer.
    fn seam_command(&self, mode: SeamMode, format: &str) -> Command {
        let mut command = owned_test_command(Path::new(env!("CARGO_BIN_EXE_ripr")));
        command
            .args(["check", "--root"])
            .arg(&self.root)
            .args(["--format", format])
            .env(CACHE_DIR_ENV, &self.cache)
            // The artifact stamps a generation time; pin it so result bytes
            // can be compared across runs.
            .env("RIPR_GENERATED_AT", "unix_ms:1700000000000");
        if let Some(bytes) = mode.shard_bytes() {
            command.env(SHARD_BYTES_ENV, bytes);
        }
        command
    }

    fn seam_result(&self, mode: SeamMode, format: &str) -> Result<Vec<u8>, String> {
        let output = self
            .seam_command(mode, format)
            .output()
            .map_err(|error| format!("run ripr check --format {format}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check --format {format} failed: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        self.masked(output.stdout)
    }

    /// JSON files of one cache layer, including any uncommitted shards.
    fn layer_entries(&self, layer: &str) -> Vec<PathBuf> {
        let layer_dir = self.cache.join(layer);
        let mut files = self.cache_files();
        files.retain(|path| {
            path.starts_with(&layer_dir)
                && path
                    .extension()
                    .is_some_and(|extension| extension == "json")
        });
        files
    }

    /// Capture the two publications from this fixture's clean classified
    /// walk once. Never learn a new key or new shard bytes during recovery.
    fn record_cold_layers(&self, mode: SeamMode) -> Result<(), String> {
        if mode == SeamMode::Sharded {
            let read = |layer| {
                ShardedLayer::read(&self.layer_entries(layer))
                    .ok_or_else(|| format!("invalid cold publication in {layer}"))
            };
            self.cold_sharded
                .set(ColdSharded {
                    full: read(FULL_SHARDED)?,
                    compact: read(COMPACT_SHARDED)?,
                })
                .map_err(|duplicate| {
                    format!(
                        "cold reference already recorded for {}",
                        duplicate.compact.manifest.display()
                    )
                })?;
        }
        self.assert_seam_layers_written(mode);
        Ok(())
    }

    fn valid_sharded_layer(&self, layer: &str, interrupted: Option<&[CacheFile]>) -> bool {
        let Some(cold) = self.cold_sharded.get() else {
            return false;
        };
        let entries = self.layer_entries(layer);
        if layer == COMPACT_SHARDED && !entries.iter().any(|p| p.ends_with("manifest.json")) {
            return interrupted.is_some_and(|before| {
                before.len() == entries.len()
                    && before
                        .iter()
                        .zip(&entries)
                        .all(|((path, bytes), observed)| {
                            path == observed && fs::read(path).as_ref().ok() == Some(bytes)
                        })
            });
        }
        let expected = if layer == COMPACT_SHARDED {
            &cold.compact
        } else {
            &cold.full
        };
        ShardedLayer::read(&entries).as_ref() == Some(expected)
    }

    /// Assert the layers a cold seam-inventory run must have written for
    /// `mode`: the corpus fingerprint, then the seam-facts and
    /// compact-classified layers in the mode's publication shape (one entry
    /// file, or a manifest plus generation shards). The other shape's
    /// directories must hold no published entry, so a mode that quietly wrote
    /// the wrong shape fails here.
    fn assert_seam_layers_written(&self, mode: SeamMode) {
        self.assert_seam_layers_written_with(mode, None);
    }

    /// The sweep starts from a successfully emptied cache. Only a committed
    /// full layer can leave compact unpublished across warm reads (#18294).
    /// Match every loose shard to this fixture's cold key, filename and bytes
    /// before the first read, then require that exact inventory afterwards.
    fn interrupted_compact(
        &self,
        mode: SeamMode,
        writer: u32,
    ) -> Result<Option<CacheSnapshot>, String> {
        if mode == SeamMode::Single {
            return Ok((!self.layer_entries("repo-seam-facts").is_empty()
                && self
                    .layer_entries("repo-compact-classified-seams")
                    .is_empty())
            .then(Vec::new));
        }
        let files = self.layer_entries(COMPACT_SHARDED);
        if files.iter().any(|p| p.ends_with("manifest.json")) {
            return Ok(None);
        }
        if !self.valid_sharded_layer(FULL_SHARDED, None) {
            assert!(
                files.is_empty(),
                "compact shards appeared before the full commit"
            );
            return Ok(None);
        }
        let cold = &self
            .cold_sharded
            .get()
            .ok_or("missing cold inventory")?
            .compact;
        let generation = files.first().and_then(|p| p.parent());
        let mut snapshot = Vec::new();
        for path in &files {
            let Some(dir) = path.parent().filter(|dir| {
                Some(*dir) == generation
                    && dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .and_then(generation_writer)
                        == Some(writer)
            }) else {
                return Err(format!("unrelated generation {}", path.display()));
            };
            let Some((_, bytes)) = cold.shards.iter().find(|(name, _)| {
                dir.parent() == cold.manifest.parent() && path == &dir.join(name)
            }) else {
                return Err(format!("unknown interrupted shard {}", path.display()));
            };
            if fs::read(path).as_ref().ok() != Some(bytes) {
                return Err(format!(
                    "stale or damaged interrupted shard {}",
                    path.display()
                ));
            }
            snapshot.push((path.clone(), bytes.clone()));
        }
        Ok(Some(snapshot))
    }

    /// Only an interrupted compact publish may be absent. Keep its exact
    /// pre-recovery entries so a later writer cannot introduce an uncommitted
    /// generation and pass as the interrupted writer (#18294).
    fn assert_seam_layers_written_with(
        &self,
        mode: SeamMode,
        interrupted_compact: Option<&[CacheFile]>,
    ) {
        // The corpus fingerprint is computed only on Unix.
        if cfg!(unix) {
            let fingerprint = self.layer_entries("repo-corpus-fingerprint");
            assert!(
                !fingerprint.is_empty(),
                "no corpus-fingerprint entry was written"
            );
        }
        for (single, sharded) in [
            ("repo-seam-facts", FULL_SHARDED),
            ("repo-compact-classified-seams", COMPACT_SHARDED),
        ] {
            let (written, absent) = if mode == SeamMode::Sharded {
                (sharded, single)
            } else {
                (single, sharded)
            };
            let entries = self.layer_entries(written);
            let interrupted = interrupted_compact.filter(|_| sharded == COMPACT_SHARDED);
            assert!(
                interrupted.is_some_and(<[_]>::is_empty) || !entries.is_empty(),
                "no entry was written under {written} for {mode:?}"
            );
            assert!(
                self.layer_entries(absent).is_empty(),
                "{absent} holds an entry although {mode:?} publishes {written}"
            );
            if mode == SeamMode::Sharded && !entries.is_empty() {
                assert!(
                    self.valid_sharded_layer(sharded, interrupted),
                    "{sharded} has neither a complete publication nor the interrupted shards"
                );
            }
        }
    }

    fn cache_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut stack = vec![self.cache.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => stack.push(path),
                    Ok(_) => files.push(path),
                    Err(_) => {}
                }
            }
        }
        files.sort();
        files
    }

    /// Every cache file with its bytes, so a later run that rewrites or
    /// adds an entry is visible.
    fn cache_snapshot(&self) -> Result<CacheSnapshot, String> {
        self.cache_files()
            .into_iter()
            .map(|path| {
                let bytes =
                    fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
                Ok((path, bytes))
            })
            .collect()
    }

    /// Temporary files an interrupted atomic write could strand.
    fn stranded_temp_files(&self) -> Vec<PathBuf> {
        let mut files = self.cache_files();
        files.retain(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".tmp") || name.starts_with(".ripr-atomic"))
        });
        files
    }
}

struct ColdSharded {
    full: ShardedLayer,
    compact: ShardedLayer,
}

/// Match store.rs publication_id exactly, including the widths of each
/// unsigned value. Round-tripping excludes signs, padding and extra fields.
fn generation_writer(name: &str) -> Option<u32> {
    let mut parts = name.strip_prefix('g')?.split('-');
    let pid = parts.next()?.parse::<u32>().ok()?;
    let nanos = parts.next()?.parse::<u128>().ok()?;
    let sequence = parts.next()?.parse::<u64>().ok()?;
    (pid != 0 && name == format!("g{pid}-{nanos}-{sequence}")).then_some(pid)
}

// The private seam_cache::ShardedCacheManifest hashes its unsigned typed
// body in declaration order. A serde_json::Value would reorder object keys.
// Mirror the wire fields here and fail closed if the writer adds a field.
#[derive(PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(skip_serializing)]
    payload_digest: String,
    sharded_cache_schema_version: String,
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    total_seams: usize,
    shard_count: usize,
    shards: Vec<ShardRef>,
    seam_limit_info: Option<ManifestLimit>,
    lexical_fallback_files: Vec<PathBuf>,
}

#[derive(PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct ShardRef {
    index: usize,
    file: String,
    seams: usize,
}

#[derive(PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestLimit {
    analyzed: usize,
    total: usize,
    source: String,
}

/// Keep the actual manifest path (including the cache key) and each
/// referenced shard's complete bytes, including its payload digest.
#[derive(PartialEq)]
struct ShardedLayer {
    manifest: PathBuf,
    metadata: Manifest,
    shards: CacheSnapshot,
}

impl ShardedLayer {
    fn read(entries: &[PathBuf]) -> Option<Self> {
        let mut manifests = entries.iter().filter(|p| p.ends_with("manifest.json"));
        let manifest = manifests.next()?;
        let dir = manifest.parent()?;
        let mut metadata: Manifest = serde_json::from_slice(&fs::read(manifest).ok()?).ok()?;
        // Verify the actual generation paths before normalizing anything.
        let digest = ripr_contract::cache_integrity::semantic_body_digest(
            "ripr-cache:ShardedCacheManifest:v1",
            &metadata,
        )
        .ok()?;
        if digest != metadata.payload_digest
            || manifests.next().is_some()
            || metadata.shard_count < 2
            || metadata.shards.len() != metadata.shard_count
        {
            return None;
        }
        let generation = metadata.shards.first()?.file.split_once('/')?.0.to_owned();
        generation_writer(&generation)?;
        // Only the new generation prefix and its verified digest vary.
        metadata.payload_digest.clear();
        // Old unreferenced generations cannot stand in for a referenced file.
        let mut shards = Vec::new();
        for (index, reference) in metadata.shards.iter_mut().enumerate() {
            let name = format!("shard-{index:05}.json");
            let file = format!("{generation}/{name}");
            let path = dir.join(&file);
            if reference.index != index || reference.file != file || !entries.contains(&path) {
                return None;
            }
            let bytes = fs::read(path).ok()?;
            let shard: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            if shard["shard_index"] != index
                || shard["shard_count"] != metadata.shard_count
                || shard["files_content_hash"] != metadata.files_content_hash
                || shard["workspace_root_hash"] != metadata.workspace_root_hash
            {
                return None;
            }
            shards.push((PathBuf::from(&name), bytes));
            reference.file = name;
        }
        Some(Self {
            manifest: manifest.clone(),
            metadata,
            shards,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.preserve_on_drop {
            eprintln!("retained lifecycle proof: {}", self.base.display());
            return;
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn same_result(label: &str, expected: &[u8], actual: &[u8]) -> Result<(), String> {
    if expected == actual {
        return Ok(());
    }
    Err(format!(
        "{label}: result differs from the cold reference run ({} vs {} bytes)",
        expected.len(),
        actual.len()
    ))
}

#[test]
fn corrupt_cache_entries_never_change_the_result() -> Result<(), String> {
    let fixture = Fixture::new("corrupt")?;
    let cold = fixture.result("ge12.diff")?;
    same_result("warm", &cold, &fixture.result("ge12.diff")?)?;
    let entries = fixture.cache_files();
    assert!(
        !entries.is_empty(),
        "fixture must populate the cache before corruption is meaningful"
    );

    let corruptions: [(&str, Corruption); 4] = [
        ("truncated", |path| {
            let bytes = fs::read(path)?;
            fs::write(path, &bytes[..bytes.len() / 2])
        }),
        ("garbage", |path| fs::write(path, b"{\"schema\":")),
        ("empty", |path| fs::write(path, b"")),
        ("non-utf8", |path| fs::write(path, [0xff, 0xfe, 0x00, 0x80])),
    ];
    for (label, corrupt) in corruptions {
        // Re-warm so every mode starts from the same intact entries.
        fixture.result("ge12.diff")?;
        for path in fixture.cache_files() {
            corrupt(&path).map_err(|error| format!("{label}: {}: {error}", path.display()))?;
        }
        same_result(label, &cold, &fixture.result("ge12.diff")?)?;
        // The run after recovery must also agree: a repaired entry is not
        // allowed to differ from the one it replaced.
        same_result(label, &cold, &fixture.result("ge12.diff")?)?;
    }
    Ok(())
}

#[test]
fn directory_in_place_of_a_cache_entry_never_changes_the_result() -> Result<(), String> {
    let fixture = Fixture::new("dir-entry")?;
    let cold = fixture.result("ge12.diff")?;
    for path in fixture.cache_files() {
        fs::remove_file(&path).map_err(|error| error.to_string())?;
        fs::create_dir(&path).map_err(|error| error.to_string())?;
    }
    same_result("directory entries", &cold, &fixture.result("ge12.diff")?)
}

#[test]
fn unusable_cache_location_never_changes_the_result() -> Result<(), String> {
    let reference = Fixture::new("unusable-ref")?;
    let cold = reference.result("ge12.diff")?;

    // The cache base is a regular file, so no entry can ever be created
    // beneath it, on any platform and for any user.
    let blocked = Fixture::new("unusable")?;
    write(&blocked.cache, "not a directory")?;
    same_result("cache base is a file", &cold, &blocked.result("ge12.diff")?)?;
    // Failing to cache must not damage the blocker itself.
    assert_eq!(
        fs::read_to_string(&blocked.cache).map_err(|error| error.to_string())?,
        "not a directory"
    );
    Ok(())
}

/// Start `command` in its own owned process group, let it run for
/// `delay_micros`, then terminate the whole group and reap it (#6663). A
/// bare `Child::kill` signals only `ripr`; a `cargo metadata` it spawned
/// could outlive the kill and keep fixture handles open. On Linux the group
/// is then listed and must be empty, so a surviving descendant fails the
/// sweep instead of leaking into the next iteration.
fn terminate_tree_after(
    command: Command,
    delay_micros: u64,
) -> Result<std::process::ExitStatus, String> {
    terminate_tree_after_with_pid(command, delay_micros).map(|(status, _)| status)
}

fn terminate_tree_after_with_pid(
    command: Command,
    delay_micros: u64,
) -> Result<(std::process::ExitStatus, u32), String> {
    let mut child = ripr::process_owner::OwnedProcess::spawn_isolated(command)
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let group = child.id();
    std::thread::sleep(Duration::from_micros(delay_micros));
    // The child may already have exited; the owner treats that as settled.
    child.terminate_tree()?;
    let status = child.wait().map_err(|error| error.to_string())?;
    let survivors = settled_group_survivors(group)?;
    assert!(
        survivors.is_empty(),
        "descendants {survivors:?} of ripr remained after the group kill after {delay_micros}us"
    );
    Ok((status, group))
}

/// Members of `group` still listed once the exits triggered by a group kill
/// have had a chance to land. The signal is delivered at once but each member
/// exits on its own schedule, so one can stay listed briefly after the leader
/// is reaped; a real survivor stays listed for the whole budget.
fn settled_group_survivors(group: u32) -> Result<Vec<u32>, String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut survivors = group_survivors(group)?;
    while !survivors.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        survivors = group_survivors(group)?;
    }
    Ok(survivors)
}

/// Pids still in process group `group`, read from `/proc`. Only Linux has
/// that interface here; elsewhere the check reports none.
#[cfg(target_os = "linux")]
fn group_survivors(group: u32) -> Result<Vec<u32>, String> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").map_err(|error| format!("read /proc: {error}"))? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        // A process can exit between listing and reading; skip it.
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // `pid (comm) state ppid pgrp ...`; comm may hold spaces and parens,
        // so split after the last ')'.
        let Some(tail) = stat.rsplit_once(')').map(|(_, tail)| tail) else {
            continue;
        };
        let mut fields = tail.split_whitespace();
        let state = fields.next();
        let pgrp = fields.nth(1).and_then(|field| field.parse::<u32>().ok());
        // A zombie is already dead and only awaits its reaper (the container
        // init can lag); it holds no handles and runs no code.
        if pgrp == Some(group) && !matches!(state, Some("Z" | "X")) {
            found.push(pid);
        }
    }
    Ok(found)
}

#[cfg(not(target_os = "linux"))]
fn group_survivors(_group: u32) -> Result<Vec<u32>, String> {
    Ok(Vec::new())
}

/// Control for the descendant check above: a group that really holds a live
/// descendant is listed before termination and empty after it, so the check
/// can fail and the group kill is what clears it.
#[cfg(target_os = "linux")]
#[test]
fn group_survivor_check_sees_a_live_descendant_until_the_group_is_terminated() -> Result<(), String>
{
    let mut command = owned_test_command(Path::new("/bin/sh"));
    command
        .args(["-c", "sleep 30 & wait"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = ripr::process_owner::OwnedProcess::spawn_isolated(command)
        .map_err(|error| format!("spawn sh: {error}"))?;
    let group = child.id();

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut members = group_survivors(group)?;
    while members.len() < 2 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        members = group_survivors(group)?;
    }
    assert!(
        members.len() >= 2,
        "the shell and its sleeping descendant should both be in group {group}: {members:?}"
    );

    child.terminate_tree()?;
    child.wait().map_err(|error| error.to_string())?;
    assert_eq!(settled_group_survivors(group)?, Vec::<u32>::new());
    Ok(())
}

/// Control for the sweep helper itself: a run that has a live descendant when
/// `terminate_tree_after` fires must come back with the group empty. A helper
/// that signalled only the direct child would leave the sleeper behind and
/// trip the helper's own survivor assertion.
#[cfg(target_os = "linux")]
#[test]
fn sweep_helper_clears_a_descendant_that_is_alive_at_the_kill() -> Result<(), String> {
    let mut command = owned_test_command(Path::new("/bin/sh"));
    command
        .args(["-c", "sleep 30 & wait"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let status = terminate_tree_after(command, 500_000)?;
    assert!(!status.success(), "the shell should have been terminated");
    Ok(())
}

#[test]
fn terminated_runs_leave_a_cache_every_later_run_agrees_with() -> Result<(), String> {
    let fixture = Fixture::new("terminated")?;
    let reference = Fixture::new("terminated-ref")?;
    let cold = reference.result("ge12.diff")?;

    let mut interrupted = 0usize;
    for delay_micros in [0u64, 300, 1_000, 3_000, 6_000, 10_000, 20_000, 40_000] {
        let _ = fs::remove_dir_all(&fixture.cache);
        let mut command = fixture.command("ge12.diff", &[]);
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env(TERMINATED_CHILD_PROFILE_ENV, TERMINATED_CHILD_PROFILE);
        let status = terminate_tree_after(command, delay_micros)?;
        if !status.success() {
            interrupted += 1;
        }

        let label = format!("terminated after {delay_micros}us");
        // A kill between temp-file creation and rename can strand a
        // `.ripr-atomic-*.tmp` file; the #6343 sweep removes only ones older
        // than 10 minutes, so a fresh strand survives the rerun. The
        // guarantee checked here is the one readers rely on: such a file is
        // never taken for an entry, so later results still match.
        same_result(&label, &cold, &fixture.result("ge12.diff")?)?;
        same_result(
            &format!("{label}, second rerun"),
            &cold,
            &fixture.result("ge12.diff")?,
        )?;
    }
    assert!(
        interrupted > 0,
        "no run was interrupted before it exited; the sweep proved nothing"
    );
    Ok(())
}

/// The torn-write oracle shared by the artifact sweeps and the non-atomic
/// control: a published artifact is the previous one or a complete new one.
fn artifact_is_previous_or_complete_new(
    observed: &[u8],
    old: &[u8],
    new: &[u8],
) -> Result<(), String> {
    if observed == old || observed == new {
        return Ok(());
    }
    Err(format!(
        "artifact is neither the previous nor a complete new artifact ({} bytes)",
        observed.len()
    ))
}

/// Run `command` in its own process group with the publish-window hook armed,
/// wait for the child to signal that its temporary file is complete and not yet
/// renamed, then terminate the whole group and reap it. Fails when no signal
/// arrives or the child exits first, so a kill that missed the window cannot
/// pass as one that landed in it.
#[cfg(debug_assertions)]
fn terminate_tree_in_publish_window(
    command: Command,
    marker: &Path,
    only_under: Option<&Path>,
) -> Result<u32, String> {
    let mut command = command;
    if let Some(directory) = only_under {
        command.env("RIPR_TEST_ATOMIC_PAUSE_ONLY_UNDER", directory);
    }
    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("RIPR_TEST_ATOMIC_PAUSE_AFTER_TEMP", marker)
        .env(TERMINATED_CHILD_PROFILE_ENV, TERMINATED_CHILD_PROFILE);
    let mut child = ripr::process_owner::OwnedProcess::spawn_isolated(command)
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let group = child.id();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        if std::time::Instant::now() >= deadline {
            child.terminate_tree()?;
            let _ = child.wait();
            return Err("the child never reached the publish window".to_string());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    child.terminate_tree()?;
    let status = child.wait().map_err(|error| error.to_string())?;
    if status.success() {
        return Err("the child exited successfully despite the publish-window kill".to_string());
    }
    let survivors = settled_group_survivors(group)?;
    assert!(
        survivors.is_empty(),
        "descendants {survivors:?} of ripr remained after the publish-window kill"
    );
    Ok(group)
}

/// `.ripr-atomic-*.tmp` files directly in `dir`.
#[cfg(debug_assertions)]
fn stranded_atomic_temps_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".ripr-atomic-") && name.ends_with(".tmp"))
        })
        .collect();
    files.sort();
    files
}

#[cfg(debug_assertions)]
#[test]
fn cache_publish_window_kill_strands_a_temp_and_later_runs_still_match_cold() -> Result<(), String>
{
    let fixture = Fixture::new("window-cache")?;
    let reference = Fixture::new("window-cache-ref")?;
    let cold = reference.result("ge12.diff")?;

    let marker = fixture.base.join("window.marker");
    terminate_tree_in_publish_window(fixture.command("ge12.diff", &[]), &marker, None)?;
    // Only the atomic writer's own temporaries count as proof the kill landed
    // between temp creation and rename.
    let stranded: Vec<PathBuf> = fixture
        .stranded_temp_files()
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".ripr-atomic-") && name.ends_with(".tmp"))
        })
        .collect();
    assert!(
        !stranded.is_empty(),
        "the kill signalled in the publish window but no stranded `.ripr-atomic-*.tmp` exists"
    );
    same_result(
        "after a publish-window kill",
        &cold,
        &fixture.result("ge12.diff")?,
    )?;
    same_result(
        "after a publish-window kill, second rerun",
        &cold,
        &fixture.result("ge12.diff")?,
    )?;
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn artifact_publish_window_kill_keeps_the_previous_artifact_and_strands_a_temp()
-> Result<(), String> {
    let fixture = Fixture::new("window-artifact")?;
    let artifact = fixture.base.join("check-artifact.json");
    let artifact_arg = artifact.display().to_string();
    let old = fixture.run("ge12.diff", &["--write-artifact", &artifact_arg])?;
    assert!(old.status.success(), "seed artifact write failed");
    let old_bytes = fs::read(&artifact).map_err(|error| error.to_string())?;
    let new_run = fixture.run("ge11.diff", &["--write-artifact", &artifact_arg])?;
    assert!(new_run.status.success(), "reference artifact write failed");
    let new_bytes = fs::read(&artifact).map_err(|error| error.to_string())?;
    assert_ne!(
        old_bytes, new_bytes,
        "fixture must produce distinguishable artifacts"
    );
    fs::write(&artifact, &old_bytes).map_err(|error| error.to_string())?;

    // A cache base that is a file makes cache writes fail quietly, so the
    // first atomic publish in the child is the artifact write.
    let blocker = fixture.base.join("cache-blocker");
    write(&blocker, "not a directory")?;
    let marker = fixture.base.join("window.marker");
    let mut command = fixture.command("ge11.diff", &["--write-artifact", &artifact_arg]);
    command.env(CACHE_DIR_ENV, &blocker);
    terminate_tree_in_publish_window(command, &marker, None)?;

    let stranded = stranded_atomic_temps_in(&fixture.base);
    assert!(
        !stranded.is_empty(),
        "the kill signalled in the publish window but no stranded temporary file exists next to the artifact"
    );
    let observed = fs::read(&artifact).map_err(|error| error.to_string())?;
    artifact_is_previous_or_complete_new(&observed, &old_bytes, &new_bytes)?;
    assert_eq!(
        observed, old_bytes,
        "the unpublished temporary file must not replace the artifact"
    );
    Ok(())
}

/// Control for the torn-write oracle (#17994): a deliberately non-atomic
/// writer that truncates the destination and writes only part of the new bytes
/// before being terminated leaves a file the oracle the artifact sweeps rely on
/// rejects. The atomic path never produces such bytes, so this proves the
/// oracle can fail and that a pass in the sweeps carries information. Test-only;
/// no production code writes this way.
#[test]
fn non_atomic_in_place_writer_fails_the_torn_write_oracle() -> Result<(), String> {
    let fixture = Fixture::new("non-atomic-control")?;
    let artifact = fixture.base.join("check-artifact.json");
    let old_bytes = b"{\"artifact\":\"previous complete content\"}".to_vec();
    let new_bytes = b"{\"artifact\":\"new complete content that is longer\"}".to_vec();
    artifact_is_previous_or_complete_new(&old_bytes, &old_bytes, &new_bytes)?;
    artifact_is_previous_or_complete_new(&new_bytes, &old_bytes, &new_bytes)?;

    fs::write(&artifact, &old_bytes).map_err(|error| error.to_string())?;
    {
        use std::io::Write;
        // Truncate in place, write half, stop: the state a kill leaves.
        let mut file = fs::File::create(&artifact).map_err(|error| error.to_string())?;
        file.write_all(&new_bytes[..new_bytes.len() / 2])
            .map_err(|error| error.to_string())?;
    }
    let observed = fs::read(&artifact).map_err(|error| error.to_string())?;
    let verdict = artifact_is_previous_or_complete_new(&observed, &old_bytes, &new_bytes);
    assert!(
        verdict.is_err(),
        "the oracle accepted a torn in-place write; it cannot detect a non-atomic writer"
    );
    Ok(())
}

#[test]
fn interrupted_artifact_write_keeps_the_previous_artifact_or_a_complete_new_one()
-> Result<(), String> {
    let fixture = Fixture::new("terminated-artifact")?;
    let artifact = fixture.base.join("check-artifact.json");
    let artifact_arg = artifact.display().to_string();

    let old = fixture.run("ge12.diff", &["--write-artifact", &artifact_arg])?;
    assert!(old.status.success(), "seed artifact write failed");
    let old_bytes = fs::read(&artifact).map_err(|error| error.to_string())?;

    // The complete new artifact, produced once without interruption by the
    // same fixture, root and artifact path the interrupted runs use: the
    // artifact records the canonical root and diff path, so bytes from any
    // other fixture could never match a run that finished before the kill.
    let new_run = fixture.run("ge11.diff", &["--write-artifact", &artifact_arg])?;
    assert!(new_run.status.success(), "reference artifact write failed");
    let new_bytes = fs::read(&artifact).map_err(|error| error.to_string())?;
    assert_ne!(
        old_bytes, new_bytes,
        "fixture must produce distinguishable artifacts"
    );
    fs::write(&artifact, &old_bytes).map_err(|error| error.to_string())?;

    let mut interrupted = 0usize;
    for delay_micros in [0u64, 500, 2_000, 5_000, 10_000, 20_000, 40_000] {
        let mut command = fixture.command("ge11.diff", &["--write-artifact", &artifact_arg]);
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env(TERMINATED_CHILD_PROFILE_ENV, TERMINATED_CHILD_PROFILE);
        let status = terminate_tree_after(command, delay_micros)?;
        if !status.success() {
            interrupted += 1;
        }

        let observed = fs::read(&artifact).map_err(|error| error.to_string())?;
        artifact_is_previous_or_complete_new(&observed, &old_bytes, &new_bytes)
            .map_err(|error| format!("terminated after {delay_micros}us: {error}"))?;
        // Restore the previous artifact so each delay races the same swap.
        fs::write(&artifact, &old_bytes).map_err(|error| error.to_string())?;
    }
    assert!(
        interrupted > 0,
        "no run was interrupted before it exited; the sweep proved nothing"
    );
    Ok(())
}

#[test]
fn concurrent_runs_on_one_cache_agree_with_the_cold_result() -> Result<(), String> {
    let reference = Fixture::new("concurrent-ref")?;
    let cold = reference.result("ge12.diff")?;
    let cold_other = reference.result("ge11.diff")?;

    for round in 0..4 {
        let fixture = Fixture::new("concurrent")?;
        // Half the runs analyze a different diff over the same cache so
        // writers race on overlapping and distinct entries.
        let results: Vec<(bool, Result<Vec<u8>, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|index| {
                    let other = index % 2 == 1;
                    let fixture = &fixture;
                    let handle = scope.spawn(move || {
                        fixture.result(if other { "ge11.diff" } else { "ge12.diff" })
                    });
                    (other, handle)
                })
                .collect();
            handles
                .into_iter()
                .map(|(other, handle)| {
                    let result = handle
                        .join()
                        .unwrap_or_else(|_| Err("run thread panicked".to_string()));
                    (other, result)
                })
                .collect()
        });
        for (other, result) in results {
            let bytes = result.map_err(|error| format!("round {round}: {error}"))?;
            same_result(
                &format!("round {round}"),
                if other { &cold_other } else { &cold },
                &bytes,
            )?;
        }
        let stranded = fixture.stranded_temp_files();
        assert!(
            stranded.is_empty(),
            "round {round}: stranded temporary files: {stranded:?}"
        );
        // And the cache the race left behind is sound as left: snapshot it
        // before any rerun, because a rerun silently repairs a malformed or
        // missing entry. Warm reruns of both diffs must agree with the cold
        // results and leave every entry byte-identical.
        let raced = fixture.cache_snapshot()?;
        assert!(!raced.is_empty(), "round {round}: the race left no cache");
        same_result(
            &format!("round {round}, post-race rerun"),
            &cold,
            &fixture.result("ge12.diff")?,
        )?;
        same_result(
            &format!("round {round}, post-race rerun of the other diff"),
            &cold_other,
            &fixture.result("ge11.diff")?,
        )?;
        let rerun = fixture.cache_snapshot()?;
        let mut changed: Vec<&PathBuf> = raced
            .iter()
            .filter(|entry| !rerun.contains(entry))
            .map(|(path, _)| path)
            .chain(
                rerun
                    .iter()
                    .filter(|entry| !raced.contains(entry))
                    .map(|(path, _)| path),
            )
            .collect();
        changed.sort();
        changed.dedup();
        assert!(
            changed.is_empty(),
            "round {round}: a warm rerun rewrote or added cache entries the race left: {changed:?}"
        );
    }
    Ok(())
}

#[test]
fn artifact_path_that_cannot_be_written_fails_loudly_and_names_the_artifact() -> Result<(), String>
{
    let fixture = Fixture::new("artifact-blocked")?;
    // The artifact's parent is a regular file, so the write cannot succeed.
    let blocker = fixture.base.join("blocker");
    write(&blocker, "file")?;
    let target = blocker.join("artifact.json");
    let target_arg = target.display().to_string();

    let output = fixture.run("ge12.diff", &["--write-artifact", &target_arg])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "unwritable artifact path must not exit success"
    );
    assert!(
        stderr.contains("artifact"),
        "error must say which write failed: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "write failure must be an error, not a panic: {stderr}"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn full_device_on_stdout_is_a_nonzero_exit_with_a_stated_cause() -> Result<(), String> {
    let fixture = Fixture::new("stdout-full")?;
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .map_err(|error| format!("open /dev/full: {error}"))?;
    let output = fixture
        .command("ge12.diff", &[])
        .stdout(Stdio::from(full))
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("run ripr check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a result that could not be delivered must not exit success"
    );
    assert!(
        stderr.contains("write to stdout failed") && stderr.contains("No space left on device"),
        "error must say what happened: {stderr}"
    );
    Ok(())
}

#[test]
fn doctor_says_when_the_cache_cannot_be_written() -> Result<(), String> {
    let fixture = Fixture::new("doctor-cache")?;
    write(&fixture.cache, "not a directory")?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["doctor", "--root"])
        .arg(&fixture.root)
        .env(CACHE_DIR_ENV, &fixture.cache)
        .output()
        .map_err(|error| format!("run ripr doctor: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The cache is optional: an unwritable one is a warning, not a failure.
    assert!(
        output.status.success(),
        "doctor must not fail on an unwritable cache: {}\nstdout: {stdout}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("~ Cache not writable") && stdout.contains("RIPR_CACHE_DIR"),
        "doctor must name the unwritable cache and the remedy: {stdout}"
    );
    Ok(())
}

// These controls qualify one single-process exporter's partial-packet
// disposition. They do not qualify Unix descendant containment, external
// SIGINT handling, or any cache-key/reuse policy.
#[cfg(all(target_os = "linux", feature = "lang-perl", feature = "lang-rust"))]
mod managed_producer {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::time::Instant;

    const PARTIAL: &str = "{\"interrupted_export\":";
    const SIDECAR: &str = "unique successful-export sidecar evidence\n";
    // Empty identity-bearing arrays have the independent SHA-256(empty)
    // fingerprint. This packet carries no invented Perl analysis facts;
    // the real Rust adapter supplies the nonempty workload witness.
    const EMPTY_PACKET: &str = r#"{"schema_version":"ripr-perl-facts-v1","packet_id":"lifecycle-empty","packet_status":"complete","packet_fingerprint":"sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","producer":{"name":"perl-ripr-facts","version":"lifecycle-fixture","capabilities":["syntax","workspace","test_facts"]},"root":{"repo_relative":".","vcs_head":null,"path_style":"repo_relative"},"input":{"base":null,"head":"HEAD","diff_id":null,"requested_fact_classes":["owners","changes","tests","oracles"]},"files":[],"owners":[],"changes":[],"tests":[],"oracles":[],"relations":[],"dynamic_boundaries":[],"verify_commands":[],"limitations":[],"provenance":[]}"#;
    const EXPORTER: &str = r#"#!/bin/bash
set -eu
out=
while (( $# > 0 )); do
    if [[ $1 == --out ]]; then out=$2; shift; fi
    shift
done
[[ -n $out ]] || exit 64
printf '%s\n' "$out" > "${RIPR_LIFECYCLE_MARKER}.path"
case $RIPR_LIFECYCLE_MODE in
    healthy|held) printf '%s\n' "$RIPR_LIFECYCLE_PACKET" > "$out" ;;
    sidecar)
        printf '%s\n' "$RIPR_LIFECYCLE_PACKET" > "$out"
        printf '%s' "$RIPR_LIFECYCLE_SIDECAR" > "${out%/*}/exporter-sidecar"
        ;;
    partial|nonzero|exit130|selfsigint|ignore|descendant)
        printf '%s' '{"interrupted_export":' > "$out"
        printf '%s' '{"interrupted_export":' > "${RIPR_LIFECYCLE_MARKER}.partial"
        ;;
    absent|directory) ;;
    *) exit 65 ;;
esac
[[ $RIPR_LIFECYCLE_MODE != ignore ]] || trap '' INT
if [[ $RIPR_LIFECYCLE_MODE == descendant ]]; then
    # A wrapper-style exporter: a child process that would outlive a
    # timeout that kills only this primary (#19412).
    sleep 30 &
    printf '%s\n' "$!" > "${RIPR_LIFECYCLE_MARKER}.descendant"
fi
printf '%s\n' "$BASHPID" > "${RIPR_LIFECYCLE_MARKER}.pid"
printf 'ready\n' > "${RIPR_LIFECYCLE_MARKER}.ready"
case $RIPR_LIFECYCLE_MODE in
    healthy|sidecar) exit 0 ;;
    nonzero) exit 17 ;;
    exit130) exit 130 ;;
    selfsigint) kill -s INT "$BASHPID"; exit 99 ;;
esac
# Builtins only: apart from the descendant mode's `sleep`, there is no
# descendant process to outlive this producer.
# The independent safety exit bounds a broken termination control.
SECONDS=0
while (( SECONDS < 8 )); do
    if [[ $RIPR_LIFECYCLE_MODE == held && -f ${RIPR_LIFECYCLE_MARKER}.release ]]; then
        exit 0
    fi
done
exit 66
"#;

    struct Attempt {
        output: Output,
        tmp: PathBuf,
        marker: PathBuf,
    }

    struct RunningAttempt {
        child: ripr::process_owner::OwnedProcess,
        marker: PathBuf,
        mode: String,
        started: Instant,
        observed_live: bool,
        planted_directory: bool,
        settled: bool,
    }

    fn setup(label: &str) -> Result<Fixture, String> {
        let bash = fs::metadata("/bin/bash")
            .map_err(|error| format!("lifecycle fixture requires /bin/bash: {error}"))?;
        if !bash.is_file() || bash.permissions().mode() & 0o111 == 0 {
            return Err("lifecycle fixture requires executable /bin/bash".to_string());
        }
        let mut fixture = Fixture::new(label)?;
        fixture.preserve_on_drop = true;
        write(
            &fixture.root.join("src/lib.rs"),
            &LIB_RS.replace("qty >= 10", "qty >= 12"),
        )?;
        fs::create_dir(fixture.root.join("lib")).map_err(|error| error.to_string())?;
        write(
            &fixture.root.join("lib/Discount.pm"),
            "package Discount;\nsub discount { return 12; }\n1;\n",
        )?;
        write(
            &fixture.base.join("managed.diff"),
            &format!(
                "{DIFF_GE_12}diff --git a/lib/Discount.pm b/lib/Discount.pm\n--- a/lib/Discount.pm\n+++ b/lib/Discount.pm\n@@ -1,3 +1,3 @@\n package Discount;\n-sub discount {{ return 10; }}\n+sub discount {{ return 12; }}\n 1;\n"
            ),
        )?;
        let exporter = fixture.base.join("exporter");
        write(&exporter, EXPORTER)?;
        fs::set_permissions(&exporter, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        let quoted_exporter = serde_json::to_string(&exporter.display().to_string())
            .map_err(|error| error.to_string())?;
        write(
            &fixture.root.join("ripr.toml"),
            &format!(
                "[perl]\nproducer = \"perl-ripr-facts\"\nexecutable = {quoted_exporter}\ntimeout_ms = 1000\ncache_dir = \"managed-packets\"\n"
            ),
        )?;
        Ok(fixture)
    }

    fn marker_pid(marker: &Path) -> Result<Option<u32>, String> {
        match fs::read_to_string(marker.with_extension("ready")) {
            Ok(text) if text == "ready\n" => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("read exporter readiness marker: {error}")),
        }
        match fs::read_to_string(marker.with_extension("pid")) {
            Ok(text) => text
                .trim()
                .parse::<u32>()
                .map(Some)
                .map_err(|error| format!("invalid exporter PID marker: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("read exporter PID marker: {error}")),
        }
    }

    fn primary_exists(pid: u32) -> Result<bool, String> {
        if pid == 0 || pid == std::process::id() {
            return Err(format!("invalid exporter primary PID: {pid}"));
        }
        match fs::metadata(format!("/proc/{pid}")) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("observe owned exporter PID {pid}: {error}")),
        }
    }

    fn temporary_path(fixture: &Fixture, marker: &Path) -> Result<PathBuf, String> {
        let reported = PathBuf::from(
            fs::read_to_string(marker.with_extension("path"))
                .map_err(|error| error.to_string())?
                .trim_end(),
        );
        // The exporter runs in the fixture root and is handed a root-relative
        // output path, so a relative report names a file under that root; `join` keeps an
        // absolute report as is.
        let tmp = fixture.root.join(reported);
        let cache = fixture.root.join("managed-packets");
        let parent = tmp.parent().ok_or("packet temporary path has no parent")?;
        // Accept the old shared location so baseline/wrong-implementation
        // controls reach the behavior assertion rather than fail at setup.
        let confined = parent == cache
            || (parent.parent() == Some(cache.as_path())
                && parent
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".ripr-perl-attempt-")));
        if !confined || tmp.extension().and_then(|value| value.to_str()) != Some("tmp") {
            return Err(format!(
                "exporter received an unexpected packet path: {tmp:?}"
            ));
        }
        Ok(tmp)
    }

    fn published_path(fixture: &Fixture, tmp: &Path) -> Result<PathBuf, String> {
        let name = tmp.file_stem().ok_or("packet temporary path has no leaf")?;
        Ok(fixture.root.join("managed-packets").join(name))
    }

    fn start_attempt(fixture: &Fixture, label: &str, mode: &str) -> Result<RunningAttempt, String> {
        start_attempt_with_stderr(fixture, label, mode, None)
    }

    fn start_attempt_with_stderr(
        fixture: &Fixture,
        label: &str,
        mode: &str,
        stderr: Option<Stdio>,
    ) -> Result<RunningAttempt, String> {
        let marker = fixture.base.join(format!("attempt-{label}"));
        let exclusive = |extension: &str| {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(marker.with_extension(extension))
                .map_err(|error| format!("create {label} {extension} capture: {error}"))
        };
        let mut command = fixture.command("managed.diff", &[]);
        if stderr.is_some() {
            command.arg("--quiet");
        }
        let packet = if mode == "sidecar" {
            EMPTY_PACKET.replace("lifecycle-empty", "lifecycle-sidecar")
        } else {
            EMPTY_PACKET.to_string()
        };
        command
            .env("RIPR_ALLOW_REPO_PERL_EXECUTABLE", "1")
            .env("RIPR_LIFECYCLE_MODE", mode)
            .env("RIPR_LIFECYCLE_MARKER", &marker)
            .env("RIPR_LIFECYCLE_PACKET", packet)
            .env("RIPR_LIFECYCLE_SIDECAR", SIDECAR)
            .stdin(Stdio::null())
            .stdout(exclusive("stdout")?)
            .stderr(stderr.unwrap_or(Stdio::from(exclusive("stderr")?)))
            .process_group(0);
        let child = ripr::process_owner::OwnedProcess::spawn(command)
            .map_err(|error| format!("spawn owned lifecycle check: {error}"))?;
        Ok(RunningAttempt {
            child,
            marker,
            mode: mode.to_string(),
            started: std::time::Instant::now(),
            observed_live: false,
            planted_directory: false,
            settled: false,
        })
    }

    impl RunningAttempt {
        fn observe_live(&mut self, fixture: &Fixture) -> Result<Option<u32>, String> {
            let Some(pid) = marker_pid(&self.marker)? else {
                return Ok(None);
            };
            if !primary_exists(pid)? {
                return Ok(None);
            }
            self.observed_live = true;
            if self.mode == "directory" && !self.planted_directory {
                let tmp = temporary_path(fixture, &self.marker)?;
                fs::create_dir(&tmp).map_err(|error| format!("plant packet blocker: {error}"))?;
                write(
                    &tmp.join("unique-evidence"),
                    "directory must survive partial-file cleanup",
                )?;
                self.planted_directory = true;
            }
            Ok(Some(pid))
        }

        fn wait_ready(&mut self, fixture: &Fixture) -> Result<(u32, PathBuf), String> {
            loop {
                if let Some(pid) = self.observe_live(fixture)? {
                    return Ok((pid, temporary_path(fixture, &self.marker)?));
                }
                if self
                    .child
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    return Err("CLI exited before its exporter was observed live".to_string());
                }
                if self.started.elapsed() >= Duration::from_secs(20) {
                    return Err("exporter readiness exceeded the independent 20s bound".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn release(&self) -> Result<(), String> {
            write(&self.marker.with_extension("release"), "release\n")
        }

        fn finish(&mut self, fixture: &Fixture) -> Result<Attempt, String> {
            let status = loop {
                self.observe_live(fixture)?;
                if let Some(status) = self.child.try_wait().map_err(|error| error.to_string())? {
                    break status;
                }
                if self.started.elapsed() >= Duration::from_secs(20) {
                    let cleanup = self.child.terminate_tree();
                    return Err(format!(
                        "lifecycle check exceeded its independent 20s bound; primary cleanup: {cleanup:?}"
                    ));
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            // The CLI has been reaped. Observe the independently marked
            // exporter before inspecting or disposing of packet artifacts.
            let pid =
                marker_pid(&self.marker)?.ok_or("exporter never reached its readiness marker")?;
            if primary_exists(pid)? {
                return Err(format!(
                    "exporter primary {pid} still exists after CLI exit"
                ));
            }
            self.settled = true;
            if matches!(
                self.mode.as_str(),
                "partial" | "absent" | "directory" | "held" | "descendant"
            ) && !self.observed_live
            {
                return Err(
                    "exporter was never observed live before its timeout/release".to_string(),
                );
            }
            let tmp = temporary_path(fixture, &self.marker)?;
            let read_capture = |extension: &str| {
                let path = self.marker.with_extension(extension);
                if fs::metadata(&path)
                    .map_err(|error| error.to_string())?
                    .len()
                    > 4 * 1024 * 1024
                {
                    return Err(format!("lifecycle {extension} capture exceeds 4 MiB"));
                }
                fs::read(&path).map_err(|error| error.to_string())
            };
            Ok(Attempt {
                output: Output {
                    status,
                    stdout: read_capture("stdout")?,
                    stderr: read_capture("stderr")?,
                },
                tmp,
                marker: self.marker.clone(),
            })
        }
    }

    impl Drop for RunningAttempt {
        fn drop(&mut self) {
            if self.settled {
                return;
            }
            // Release the healthy sibling even when an overlap assertion
            // failed, then observe/reap both owned processes before the
            // fixture's failure-preservation guard can leave its scratch.
            if self.mode == "held"
                && let Err(error) = self.release()
            {
                eprintln!("failed to release owned exporter gate: {error}");
            }
            loop {
                match self.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if self.started.elapsed() < Duration::from_secs(20) => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    observation => {
                        let cleanup = self.child.terminate_tree();
                        eprintln!(
                            "lifecycle emergency observation {observation:?}; owned CLI cleanup: {cleanup:?}"
                        );
                        break;
                    }
                }
            }
            let settlement_started = std::time::Instant::now();
            loop {
                match marker_pid(&self.marker).and_then(|pid| pid.map(primary_exists).transpose()) {
                    Ok(Some(false)) => break,
                    Ok(Some(true)) if settlement_started.elapsed() < Duration::from_secs(8) => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    observation => {
                        eprintln!(
                            "exporter emergency settlement not established: {observation:?}; retained marker {}",
                            self.marker.display()
                        );
                        break;
                    }
                }
            }
        }
    }

    fn attempt(fixture: &Fixture, label: &str, mode: &str) -> Result<Attempt, String> {
        start_attempt(fixture, label, mode)?.finish(fixture)
    }

    fn report(output: &Output) -> Result<serde_json::Value, String> {
        if output.status.code() != Some(0) {
            return Err(format!(
                "other languages must continue after exporter failure: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("CLI did not emit report JSON: {error}"))?;
        if !report["findings"]
            .as_array()
            .is_some_and(|findings| findings.iter().any(|finding| finding["language"] == "rust"))
        {
            return Err("real Rust analysis produced no Rust findings".to_string());
        }
        Ok(report)
    }

    fn degraded(attempt: &Attempt, expected_cause: &str) -> Result<(), String> {
        let report = report(&attempt.output)?;
        let outcome = &report["analysis_outcome"];
        if outcome["analysis_complete"] != false
            || outcome["outcome"]["kind"] != "partial_with_limitations"
            || !outcome["outcome"]["limitations"]
                .as_array()
                .is_some_and(|limits| {
                    limits
                        .iter()
                        .any(|limit| limit["kind"] == "producer_failure")
                })
            || !report["language_runs"].as_array().is_some_and(|runs| {
                runs.iter().any(|run| {
                    run["language"] == "perl"
                        && run["status"] == "failed"
                        && run["reason"]
                            .as_str()
                            .is_some_and(|reason| reason.contains(expected_cause))
                })
            })
        {
            return Err(format!(
                "exporter failure was not truthfully degraded: {report}"
            ));
        }
        let stderr = String::from_utf8_lossy(&attempt.output.stderr);
        if !stderr.contains(expected_cause) || stderr.contains("panicked") {
            return Err(format!("stderr lost the exporter failure: {stderr}"));
        }
        Ok(())
    }

    fn healthy(attempt: &Attempt) -> Result<(), String> {
        let report = report(&attempt.output)?;
        if report["analysis_outcome"]["analysis_complete"] != true
            || !report["preview_languages"].as_array().is_some_and(|runs| {
                runs.iter()
                    .any(|run| run["language"] == "perl" && run["analyzed"] == true)
            })
        {
            return Err(format!(
                "healthy exporter was not consumed successfully: {report}"
            ));
        }
        if attempt.tmp.exists() {
            return Err("healthy publication left its temporary packet".to_string());
        }
        Ok(())
    }

    fn staging_removed(fixture: &Fixture, tmp: &Path) -> Result<(), String> {
        let parent = tmp.parent().ok_or("packet temporary path has no parent")?;
        if parent != fixture.root.join("managed-packets") && parent.exists() {
            return Err(format!(
                "settled attempt left its empty staging directory: {}",
                parent.display()
            ));
        }
        Ok(())
    }

    #[test]
    fn managed_exporter_timeout_discards_partial_preserves_published_packet_and_restarts()
    -> Result<(), String> {
        let mut fixture = setup("managed-timeout")?;
        let cold = attempt(&fixture, "cold", "healthy")?;
        healthy(&cold)?;
        let packet = published_path(&fixture, &cold.tmp)?;
        let published = fs::read(&packet).map_err(|error| error.to_string())?;
        let source =
            fs::read(fixture.root.join("src/lib.rs")).map_err(|error| error.to_string())?;
        let failed = attempt(&fixture, "timeout", "partial")?;
        degraded(&failed, "timed out")?;
        if published_path(&fixture, &failed.tmp)? != packet {
            return Err("timeout changed the same-config final packet/cache identity".to_string());
        }
        if failed.tmp == cold.tmp {
            return Err("separate exporter attempts shared a temporary packet path".to_string());
        }
        if fs::read(failed.marker.with_extension("partial")).map_err(|error| error.to_string())?
            != PARTIAL.as_bytes()
        {
            return Err("producer did not retain its original partial-write witness".to_string());
        }
        if fs::read(&packet).map_err(|error| error.to_string())? != published {
            return Err("timeout changed the previously published packet".to_string());
        }
        if failed.tmp.exists() {
            return Err(format!(
                "settled exporter timeout left unpublished partial packet: {}",
                failed.tmp.display()
            ));
        }
        staging_removed(&fixture, &failed.tmp)?;
        let restarted = attempt(&fixture, "restart", "healthy")?;
        healthy(&restarted)?;
        if published_path(&fixture, &restarted.tmp)? != packet {
            return Err("restart changed the same-config final packet/cache identity".to_string());
        }
        if restarted.tmp == cold.tmp || restarted.tmp == failed.tmp {
            return Err("restart reused another attempt's temporary packet path".to_string());
        }
        staging_removed(&fixture, &cold.tmp)?;
        staging_removed(&fixture, &restarted.tmp)?;
        same_result(
            "managed timeout restart",
            &cold.output.stdout,
            &restarted.output.stdout,
        )?;
        if fs::read(fixture.root.join("src/lib.rs")).map_err(|error| error.to_string())? != source {
            return Err("timeout/restart changed the analyzed source".to_string());
        }
        fixture.preserve_on_drop = false;
        Ok(())
    }

    /// Whether `pid` is still running: gone and zombie both read `false`.
    fn process_running(pid: u32) -> Result<bool, String> {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => {
                let state = stat
                    .rsplit_once(')')
                    .and_then(|(_, tail)| tail.split_whitespace().next())
                    .ok_or_else(|| format!("malformed /proc/{pid}/stat"))?;
                Ok(state != "Z" && state != "X")
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("observe exporter descendant {pid}: {error}")),
        }
    }

    #[test]
    fn managed_exporter_timeout_terminates_the_exporters_descendants() -> Result<(), String> {
        // #19412: a wrapper exporter's child must not outlive the timeout.
        // Killing only the primary re-parents this `sleep`, which then keeps
        // running for its full 30 s.
        let mut fixture = setup("managed-timeout-descendant")?;
        let failed = attempt(&fixture, "timeout", "descendant")?;
        let descendant = fs::read_to_string(failed.marker.with_extension("descendant"))
            .map_err(|error| format!("read exporter descendant marker: {error}"))?
            .trim()
            .parse::<u32>()
            .map_err(|error| format!("invalid exporter descendant PID: {error}"))?;
        // A terminated descendant may stay a zombie until init reaps it; it must
        // not still be running.
        let observed = Instant::now();
        while process_running(descendant)? {
            if observed.elapsed() >= Duration::from_secs(2) {
                let _ = nix::sys::signal::kill(
                    nix::unistd::Pid::from_raw(
                        i32::try_from(descendant).map_err(|error| error.to_string())?,
                    ),
                    nix::sys::signal::Signal::SIGKILL,
                );
                return Err(format!(
                    "exporter descendant {descendant} kept running after the exporter timed out"
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        degraded(&failed, "timed out")?;
        staging_removed(&fixture, &failed.tmp)?;
        fixture.preserve_on_drop = false;
        Ok(())
    }

    #[test]
    fn managed_exporter_timeout_without_a_partial_packet_is_a_cleanup_noop() -> Result<(), String> {
        let mut fixture = setup("managed-timeout-no-packet")?;
        let failed = attempt(&fixture, "timeout", "absent")?;
        degraded(&failed, "timed out")?;
        if failed.tmp.exists() || published_path(&fixture, &failed.tmp)?.exists() {
            return Err("no-write timeout manufactured a packet".to_string());
        }
        staging_removed(&fixture, &failed.tmp)?;
        if String::from_utf8_lossy(&failed.output.stderr).contains("cleanup failed") {
            return Err("absent temporary packet was treated as a cleanup failure".to_string());
        }
        fixture.preserve_on_drop = false;
        Ok(())
    }

    #[test]
    fn managed_exporter_nonzero_exit_rejects_partial_and_preserves_published_packet()
    -> Result<(), String> {
        let mut fixture = setup("managed-nonzero")?;
        let cold = attempt(&fixture, "cold", "healthy")?;
        healthy(&cold)?;
        let packet = published_path(&fixture, &cold.tmp)?;
        let published = fs::read(&packet).map_err(|error| error.to_string())?;
        let failed = attempt(&fixture, "nonzero", "nonzero")?;
        degraded(&failed, "non-zero")?;
        if failed.tmp.exists() {
            return Err("nonzero exporter left its rejected partial packet".to_string());
        }
        if fs::read(&packet).map_err(|error| error.to_string())? != published {
            return Err("nonzero exporter changed the published packet".to_string());
        }
        staging_removed(&fixture, &failed.tmp)?;
        fixture.preserve_on_drop = false;
        Ok(())
    }

    #[test]
    fn managed_exporter_independent_interrupt_statuses_remain_failures() -> Result<(), String> {
        for (mode, cause) in [("exit130", "exit status: 130"), ("selfsigint", "signal: 2")] {
            let mut fixture = setup(&format!("managed-{mode}"))?;
            let cold = attempt(&fixture, "cold", "healthy")?;
            healthy(&cold)?;
            let packet = published_path(&fixture, &cold.tmp)?;
            let published = fs::read(&packet).map_err(|error| error.to_string())?;
            let failed = attempt(&fixture, mode, mode)?;
            degraded(&failed, cause)?;
            let stderr = String::from_utf8_lossy(&failed.output.stderr);
            if stderr.contains("check interrupted") || stderr.contains("analysis cancelled") {
                return Err(format!(
                    "{mode} was misreported as CLI interruption: {stderr}"
                ));
            }
            if published_path(&fixture, &failed.tmp)? != packet
                || fs::read(failed.marker.with_extension("partial"))
                    .map_err(|error| error.to_string())?
                    != PARTIAL.as_bytes()
                || failed.tmp.exists()
                || fs::read(&packet).map_err(|error| error.to_string())? != published
            {
                return Err(format!(
                    "{mode} changed the published packet or retained its partial"
                ));
            }
            staging_removed(&fixture, &failed.tmp)?;
            fixture.preserve_on_drop = false;
        }
        Ok(())
    }

    #[test]
    fn managed_exporter_timeout_retains_directory_evidence_and_reports_cleanup_failure()
    -> Result<(), String> {
        let mut fixture = setup("managed-timeout-directory")?;
        let cold = attempt(&fixture, "cold", "healthy")?;
        healthy(&cold)?;
        let packet = published_path(&fixture, &cold.tmp)?;
        let published = fs::read(&packet).map_err(|error| error.to_string())?;
        let failed = attempt(&fixture, "timeout", "directory")?;
        degraded(&failed, "timed out")?;
        let evidence = failed.tmp.join("unique-evidence");
        if published_path(&fixture, &failed.tmp)? != packet
            || !failed.tmp.is_dir()
            || fs::read_to_string(&evidence).map_err(|error| error.to_string())?
                != "directory must survive partial-file cleanup"
            || fs::read(&packet).map_err(|error| error.to_string())? != published
        {
            return Err("cleanup destroyed directory evidence or the published packet".to_string());
        }
        let stderr = String::from_utf8_lossy(&failed.output.stderr);
        if !stderr.contains("partial")
            || !stderr.contains("packet")
            || !(stderr.contains("cleanup failed") || stderr.contains("failed to remove"))
            || !stderr.contains(&failed.tmp.display().to_string())
        {
            return Err(format!(
                "partial-packet cleanup failure was not reported: {stderr}"
            ));
        }
        // An independently staged retry succeeds with the blocker still in
        // place: no deletion or move is needed to manufacture recovery.
        let restarted = attempt(&fixture, "restart", "healthy")?;
        healthy(&restarted)?;
        if restarted.tmp == failed.tmp || published_path(&fixture, &restarted.tmp)? != packet {
            return Err(
                "retry reused blocked staging or changed the final packet identity".to_string(),
            );
        }
        same_result(
            "directory blocker recovery",
            &cold.output.stdout,
            &restarted.output.stdout,
        )?;
        if fs::read_to_string(&evidence).map_err(|error| error.to_string())?
            != "directory must survive partial-file cleanup"
        {
            return Err("healthy retry changed the retained blocker evidence".to_string());
        }
        // Keep this control's unique blocker witness for the proof owner.
        fixture.preserve_on_drop = true;
        Ok(())
    }

    #[test]
    fn managed_exporter_timeout_preserves_overlapping_live_sibling_packet() -> Result<(), String> {
        let mut fixture = setup("managed-overlap")?;
        let config = fixture.root.join("ripr.toml");
        let configured = fs::read_to_string(&config).map_err(|error| error.to_string())?;
        write(
            &config,
            &configured.replace("timeout_ms = 1000", "timeout_ms = 3000"),
        )?;
        let cold = attempt(&fixture, "cold", "healthy")?;
        healthy(&cold)?;
        let packet = published_path(&fixture, &cold.tmp)?;
        let published = fs::read(&packet).map_err(|error| error.to_string())?;

        let mut timed = start_attempt(&fixture, "timeout", "partial")?;
        let (_, timed_tmp) = timed.wait_ready(&fixture)?;
        std::thread::sleep(Duration::from_millis(1500));
        if timed
            .child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Err("first CLI finished before a sibling could overlap it".to_string());
        }
        let mut sibling = start_attempt(&fixture, "sibling", "held")?;
        let (sibling_pid, sibling_tmp) = sibling.wait_ready(&fixture)?;
        let sibling_bytes = fs::read(&sibling_tmp).map_err(|error| error.to_string())?;
        if sibling_bytes != format!("{EMPTY_PACKET}\n").as_bytes() {
            return Err("held sibling did not stage its independently valid packet".to_string());
        }

        // Every error in this block releases/reaps the sibling through its
        // guard before failure scratch can be retained or inspected later.
        let ownership = (|| {
            let failed = timed.finish(&fixture)?;
            degraded(&failed, "timed out")?;
            if timed_tmp == sibling_tmp {
                return Err(
                    "overlapping same-config exporters shared their temporary packet path"
                        .to_string(),
                );
            }
            if published_path(&fixture, &timed_tmp)? != packet
                || published_path(&fixture, &sibling_tmp)? != packet
            {
                return Err("attempt isolation changed the final packet/cache key".to_string());
            }
            if failed.tmp.exists() {
                return Err("timed-out owner retained its own partial packet".to_string());
            }
            staging_removed(&fixture, &failed.tmp)?;
            if !primary_exists(sibling_pid)?
                || sibling
                    .child
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
            {
                return Err("sibling was not live after the other attempt timed out".to_string());
            }
            if fs::read(&sibling_tmp).map_err(|error| error.to_string())? != sibling_bytes {
                return Err(
                    "timeout cleanup deleted or changed the live sibling's packet".to_string(),
                );
            }
            if fs::read(&packet).map_err(|error| error.to_string())? != published {
                return Err(
                    "timeout or held sibling changed the previously published packet".to_string(),
                );
            }
            Ok(())
        })();
        // Release first, even if the ownership oracle failed. Finish both
        // process observations before returning that failure to the caller.
        let release = sibling.release();
        let sibling_result = sibling.finish(&fixture);
        let timed_settlement = if timed.settled {
            Ok(())
        } else {
            timed.finish(&fixture).map(|_| ())
        };
        ownership?;
        release?;
        timed_settlement?;
        let completed = sibling_result?;
        healthy(&completed)?;
        staging_removed(&fixture, &completed.tmp)?;
        same_result(
            "overlapping sibling recovery",
            &cold.output.stdout,
            &completed.output.stdout,
        )?;
        fixture.preserve_on_drop = false;
        Ok(())
    }

    #[test]
    fn managed_exporter_success_consumes_published_packet_when_sidecar_blocks_staging_cleanup()
    -> Result<(), String> {
        let mut fixture = setup("managed-success-sidecar")?;
        let cold = attempt(&fixture, "cold", "healthy")?;
        healthy(&cold)?;
        let packet = published_path(&fixture, &cold.tmp)?;
        let previous = fs::read(&packet).map_err(|error| error.to_string())?;
        let exported = attempt(&fixture, "sidecar", "sidecar")?;
        let expected_packet = format!(
            "{}\n",
            EMPTY_PACKET.replace("lifecycle-empty", "lifecycle-sidecar")
        );
        let published = fs::read(&packet).map_err(|error| error.to_string())?;
        if published != expected_packet.as_bytes() || published == previous {
            return Err(
                "successful sidecar exporter did not publish its distinguishable valid packet"
                    .to_string(),
            );
        }
        if exported.tmp.exists() {
            return Err("successful sidecar exporter retained its unpublished packet".to_string());
        }
        let staging = exported
            .tmp
            .parent()
            .ok_or("sidecar packet has no staging parent")?;
        let sidecar = staging.join("exporter-sidecar");
        if fs::read(&sidecar).map_err(|error| error.to_string())? != SIDECAR.as_bytes() {
            return Err(
                "successful publication changed or deleted unique sidecar evidence".to_string(),
            );
        }
        // Inspect publication and retained bytes before challenging the
        // rendered outcome: a cleanup error after commit must not report
        // producer failure while the new packet is already visible.
        healthy(&exported)?;
        let stderr = String::from_utf8_lossy(&exported.output.stderr);
        if !stderr.contains("published")
            || !stderr.contains("packet")
            || !stderr.contains(&packet.display().to_string())
            || !stderr.contains("staging cleanup failed")
            || !stderr.contains("retained")
            || !stderr.contains(&staging.display().to_string())
            || stderr.contains("Perl facts exporter failed:")
            || String::from_utf8_lossy(&exported.output.stdout).contains("\"producer_failure\"")
        {
            return Err(format!(
                "published packet/staging warning was not truthful: {stderr}"
            ));
        }

        let restarted = attempt(&fixture, "restart", "healthy")?;
        healthy(&restarted)?;
        if restarted.tmp == exported.tmp || published_path(&fixture, &restarted.tmp)? != packet {
            return Err(
                "healthy retry reused retained sidecar staging or changed final identity"
                    .to_string(),
            );
        }
        staging_removed(&fixture, &restarted.tmp)?;
        same_result(
            "successful sidecar retry",
            &cold.output.stdout,
            &restarted.output.stdout,
        )?;
        if fs::read(&sidecar).map_err(|error| error.to_string())? != SIDECAR.as_bytes() {
            return Err(
                "healthy retry changed retained successful-export sidecar evidence".to_string(),
            );
        }
        // Retain the unique sidecar witness for the proof owner on success.
        fixture.preserve_on_drop = true;
        Ok(())
    }
    // Linux observations distinguish stopped execution from application-owned
    // reaping. The test subreaper only settles failed-test witnesses, after
    // the assertion; it cannot supply the product's success observation.
    #[cfg(target_os = "linux")]
    mod interruption {
        use super::*;
        use nix::sys::signal::{Signal, kill, killpg, raise};
        use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
        use nix::unistd::Pid;
        use std::io::Read;
        use std::os::unix::process::ExitStatusExt;
        use std::sync::Mutex;

        static SUBREAPER: Mutex<()> = Mutex::new(());

        struct Reaper {
            prior: bool,
            producer: Option<Pid>,
        }

        impl Reaper {
            fn new() -> Result<Self, String> {
                let prior = nix::sys::prctl::get_child_subreaper().map_err(|e| e.to_string())?;
                nix::sys::prctl::set_child_subreaper(true).map_err(|e| e.to_string())?;
                Ok(Self {
                    prior,
                    producer: None,
                })
            }
        }

        impl Drop for Reaper {
            fn drop(&mut self) {
                if let Some(pid) = self.producer {
                    // StillAlive proves this exact PID is our adopted child.
                    // ECHILD means the CLI already reaped it; never signal an
                    // unowned PID merely because its integer was recorded.
                    match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
                        Ok(WaitStatus::StillAlive) => {
                            let _ = kill(pid, Signal::SIGKILL);
                            let _ = waitpid(pid, None);
                        }
                        Ok(_) | Err(nix::errno::Errno::ECHILD) => {}
                        Err(error) => eprintln!("owned failed-test witness reap: {error}"),
                    }
                }
                if let Err(error) = nix::sys::prctl::set_child_subreaper(self.prior) {
                    eprintln!("restore test subreaper: {error}");
                }
            }
        }

        fn pid(value: u32) -> Result<Pid, String> {
            i32::try_from(value)
                .map(Pid::from_raw)
                .map_err(|e| e.to_string())
        }

        fn normalized(fixture: &Fixture, bytes: &[u8]) -> Result<String, String> {
            String::from_utf8(bytes.to_vec())
                .map(|text| text.replace(&fixture.base.display().to_string(), "<fixture>"))
                .map_err(|e| e.to_string())
        }

        fn assert_sigint(mode: &str, cli_only: bool) -> Result<(), String> {
            let _serial = SUBREAPER.lock().map_err(|e| e.to_string())?;
            let mut reaper = Reaper::new()?;
            let fixture = setup(&format!("sigint-{mode}"))?;
            let config = fixture.root.join("ripr.toml");
            let text = fs::read_to_string(&config).map_err(|e| e.to_string())?;
            let long_timeout = text.replace("timeout_ms = 1000", "timeout_ms = 30000");
            if long_timeout == text || !long_timeout.contains("timeout_ms = 30000") {
                return Err("30s timeout setup did not take effect".to_string());
            }
            write(&config, &long_timeout)?;
            let seed = attempt(&fixture, "seed", "healthy")?;
            healthy(&seed)?;
            let published_path = published_path(&fixture, &seed.tmp)?;
            let published = fs::read(&published_path).map_err(|e| e.to_string())?;
            let source = fs::read(fixture.root.join("src/lib.rs")).map_err(|e| e.to_string())?;
            let prior = fixture
                .root
                .join("managed-packets/prior-staging/unique-evidence");
            fs::create_dir_all(prior.parent().ok_or("prior evidence parent")?)
                .map_err(|e| e.to_string())?;
            write(&prior, "prior user evidence")?;
            let mut running = start_attempt(&fixture, "interrupt", mode)?;
            let (producer, tmp) = running.wait_ready(&fixture)?;
            reaper.producer = Some(pid(producer)?);
            if mode != "directory"
                && fs::read(&tmp).map_err(|e| e.to_string())? != PARTIAL.as_bytes()
            {
                return Err("SIGINT setup did not produce real partial bytes".to_string());
            }
            if running
                .child
                .try_wait()
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err("SIGINT setup CLI was not live".to_string());
            }
            if nix::unistd::getpgid(Some(pid(producer)?)).map_err(|e| e.to_string())?
                != pid(running.child.id())?
            {
                return Err("exporter escaped the owned CLI process group".to_string());
            }
            let signalled = std::time::Instant::now();
            if cli_only {
                // Leave the exporter live so only the CLI's cancellation
                // owner can stop and reap it. The existing group-signal
                // cases separately cover terminal-style SIGINT delivery.
                kill(pid(running.child.id())?, Signal::SIGINT).map_err(|e| e.to_string())?;
            } else {
                killpg(pid(running.child.id())?, Signal::SIGINT).map_err(|e| e.to_string())?;
            }
            let status = loop {
                if let Some(status) = running.child.try_wait().map_err(|e| e.to_string())? {
                    break status;
                }
                if signalled.elapsed() >= Duration::from_secs(5) {
                    return Err(
                        "first SIGINT exceeded 5s, below 30s timeout and 8s safety exit"
                            .to_string(),
                    );
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            // Observe before any test-side waitpid or emergency cleanup.
            let producer_exists = primary_exists(producer)?;
            running.settled = true;
            let stdout =
                fs::read(running.marker.with_extension("stdout")).map_err(|e| e.to_string())?;
            let stderr = fs::read_to_string(running.marker.with_extension("stderr"))
                .map_err(|e| e.to_string())?;
            eprintln!(
                "SIGINT receipt mode={mode} target={} cli={} producer={producer} status={status:?} producer_exists={producer_exists} elapsed_ms={} tmp={} fixture={}",
                if cli_only { "cli" } else { "group" },
                running.child.id(),
                signalled.elapsed().as_millis(),
                tmp.display(),
                fixture.base.display()
            );
            if producer_exists {
                return Err(format!(
                    "producer {producer} still exists, including zombie, after CLI exit; application reaping absent"
                ));
            }
            if status.code() != Some(130) || !stdout.is_empty() {
                return Err(format!(
                    "interruption status/stdout dishonest: {status:?}, {} bytes",
                    stdout.len()
                ));
            }
            if !stderr.contains("check interrupted")
                || !stderr.contains("rerun the same command")
                || !stderr.contains("staging")
                || !stderr.contains("analysis cancelled: Cancelled")
                || stderr.contains("exited with status")
                || stderr.contains("timed out")
                || stderr.contains("other languages continue")
                || stderr.contains("non-zero")
            {
                return Err(format!(
                    "interruption recovery guidance/degradation: {stderr}"
                ));
            }
            if mode == "directory" {
                if !stderr.contains(&tmp.display().to_string())
                    || fs::read_to_string(tmp.join("unique-evidence")).map_err(|e| e.to_string())?
                        != "directory must survive partial-file cleanup"
                    || !stderr.contains("cleanup")
                {
                    return Err("cleanup blocker was not preserved and named".to_string());
                }
            } else {
                if tmp.exists() {
                    return Err("own interrupted partial was retained".to_string());
                }
                staging_removed(&fixture, &tmp)?;
            }
            if fs::read(&published_path).map_err(|e| e.to_string())? != published
                || fs::read_to_string(&prior).map_err(|e| e.to_string())? != "prior user evidence"
                || fs::read(fixture.root.join("src/lib.rs")).map_err(|e| e.to_string())? != source
            {
                return Err(
                    "interruption changed prior packet, evidence, or user source".to_string(),
                );
            }
            let repeat = attempt(&fixture, "repeat", "healthy")?;
            healthy(&repeat)?;
            if repeat.output.stdout != seed.output.stdout {
                return Err("repeat differs from same-root healthy seed".to_string());
            }
            if fs::read(&published_path).map_err(|e| e.to_string())? != published
                || fs::read_to_string(&prior).map_err(|e| e.to_string())? != "prior user evidence"
                || fs::read(fixture.root.join("src/lib.rs")).map_err(|e| e.to_string())? != source
            {
                return Err("healthy repeat changed prior packet, evidence, or source".to_string());
            }
            if mode == "directory"
                && fs::read_to_string(tmp.join("unique-evidence")).map_err(|e| e.to_string())?
                    != "directory must survive partial-file cleanup"
            {
                return Err("healthy repeat changed cleanup blocker evidence".to_string());
            }
            let cold = setup(&format!("sigint-cold-{mode}"))?;
            let cold_config = cold.root.join("ripr.toml");
            // Same trusted exporter and exact config; root/cache/output are
            // independently created, so the comparison cannot reuse packets.
            write(&cold_config, &long_timeout)?;
            let cold_output = attempt(&cold, "cold", "healthy")?;
            healthy(&cold_output)?;
            if normalized(&fixture, &repeat.output.stdout)?
                != normalized(&cold, &cold_output.output.stdout)?
            {
                return Err(
                    "healthy repeat differs from independent cold JSON after root normalization"
                        .to_string(),
                );
            }
            Ok(())
        }

        #[test]
        fn managed_sigint_reaps_partial_and_repeats() -> Result<(), String> {
            assert_sigint("partial", false)
        }
        #[test]
        fn managed_sigint_reaps_ignoring_exporter() -> Result<(), String> {
            assert_sigint("ignore", false)
        }
        #[test]
        fn managed_sigint_names_retained_directory() -> Result<(), String> {
            assert_sigint("directory", false)
        }
        #[test]
        fn cli_sigint_reaps_ignoring_exporter() -> Result<(), String> {
            assert_sigint("ignore", true)
        }
        #[test]
        fn cli_sigint_names_retained_directory() -> Result<(), String> {
            assert_sigint("directory", true)
        }

        /// Kernel wait channel of every thread of `pid`. A thread that exits
        /// between the directory listing and the read (NotFound or ESRCH) is skipped; an
        /// unreadable instrument is an error, not an empty observation.
        fn task_wchans(pid: u32) -> Result<Vec<String>, String> {
            let mut waits = Vec::new();
            for entry in fs::read_dir(format!("/proc/{pid}/task"))
                .map_err(|e| format!("observe Linux blocked-I/O instrument: {e}"))?
            {
                let entry = entry.map_err(|e| e.to_string())?;
                match fs::read_to_string(entry.path().join("wchan")) {
                    Ok(wait) => waits.push(wait),
                    // A thread can exit after the listing (NotFound) or between
                    // open and read (ESRCH).
                    Err(e)
                        if e.kind() == std::io::ErrorKind::NotFound
                            || e.raw_os_error() == Some(nix::errno::Errno::ESRCH as i32) => {}
                    Err(e) => return Err(format!("observe Linux blocked-I/O instrument: {e}")),
                }
            }
            if waits.is_empty() {
                return Err(
                    "observe Linux blocked-I/O instrument: no thread wchan readable".to_string(),
                );
            }
            Ok(waits)
        }

        fn wait_blocked(
            child: &mut ripr::process_owner::OwnedProcess,
            operation: &str,
        ) -> Result<(), String> {
            let started = std::time::Instant::now();
            loop {
                if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                    return Err("CLI exited before blocked-I/O observation".to_string());
                }
                // The budgeted check runs on a worker thread (check_budget.rs), so the main
                // thread waits on a futex while a sibling thread holds the blocking
                // I/O. Observe every thread of the CLI, not only the leader.
                let wait = task_wchans(child.id())?;
                if wait.iter().any(|w| w.contains(operation)) {
                    return Ok(());
                }
                if started.elapsed() > Duration::from_secs(5) {
                    return Err(format!(
                        "CLI did not reach {operation}; last wchan per thread={wait:?}"
                    ));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn native_interrupt(child: &mut ripr::process_owner::OwnedProcess) -> Result<(), String> {
            kill(pid(child.id())?, Signal::SIGINT).map_err(|e| e.to_string())?;
            let started = std::time::Instant::now();
            loop {
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    if status.signal() != Some(2) {
                        return Err(format!("expected native first SIGINT, got {status:?}"));
                    }
                    return Ok(());
                }
                if started.elapsed() > Duration::from_secs(5) {
                    child.terminate_tree()?;
                    return Err("first SIGINT swallowed during blocking I/O".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn held_input(fifo: bool) -> Result<(), String> {
            let mut fixture = Fixture::new("native-input")?;
            fixture.preserve_on_drop = true;
            let input = fixture.base.join(if fifo { "held.fifo" } else { "-" });
            if fifo {
                nix::unistd::mkfifo(
                    &input,
                    nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
                )
                .map_err(|e| e.to_string())?;
            }
            let capture = fixture.base.join("native-stdout");
            let mut command = owned_test_command(Path::new(env!("CARGO_BIN_EXE_ripr")));
            command
                .args(["check", "--root"])
                .arg(&fixture.root)
                .arg("--diff")
                .arg(if fifo {
                    input.as_os_str()
                } else {
                    std::ffi::OsStr::new("-")
                })
                .args(["--format", "json"])
                .stdin(Stdio::piped())
                .stdout(fs::File::create(&capture).map_err(|e| e.to_string())?)
                .stderr(Stdio::null());
            let mut child =
                ripr::process_owner::OwnedProcess::spawn(command).map_err(|e| e.to_string())?;
            let _writer = child
                .stdin_pipe()
                .take()
                .ok_or("missing held stdin writer")?;
            wait_blocked(
                &mut child,
                if fifo {
                    "wait_for_partner"
                } else {
                    "pipe_read"
                },
            )?;
            native_interrupt(&mut child)?;
            if fs::metadata(&capture).map_err(|e| e.to_string())?.len() != 0
                || fs::read_to_string(fixture.root.join("src/lib.rs")).map_err(|e| e.to_string())?
                    != LIB_RS
            {
                return Err("native input interrupt changed output/source".to_string());
            }
            Ok(())
        }
        #[test]
        fn native_sigint_interrupts_held_stdin() -> Result<(), String> {
            held_input(false)
        }
        #[test]
        fn native_sigint_interrupts_unopened_fifo() -> Result<(), String> {
            held_input(true)
        }

        #[test]
        fn native_sigint_interrupts_unread_stdout() -> Result<(), String> {
            let mut fixture = Fixture::new("native-stdout")?;
            fixture.preserve_on_drop = true;
            let full = fixture.result("ge12.diff")?;
            let (read, writer) = nix::unistd::pipe().map_err(|e| e.to_string())?;
            let capacity = nix::fcntl::fcntl(&writer, nix::fcntl::FcntlArg::F_SETPIPE_SZ(4096))
                .map_err(|e| e.to_string())?;
            if full.len() <= usize::try_from(capacity).map_err(|e| e.to_string())? {
                return Err("stdout fixture does not exceed pipe capacity".to_string());
            }
            let mut command = fixture.command("ge12.diff", &[]);
            command
                .stdin(Stdio::null())
                .stdout(fs::File::from(writer))
                .stderr(Stdio::null());
            let mut child =
                ripr::process_owner::OwnedProcess::spawn(command).map_err(|e| e.to_string())?;
            wait_blocked(&mut child, "pipe_write")?;
            native_interrupt(&mut child)?;
            let mut partial = Vec::new();
            fs::File::from(read)
                .read_to_end(&mut partial)
                .map_err(|e| e.to_string())?;
            if partial.is_empty() || partial.len() >= full.len() {
                return Err("stdout was drained or never reached before interruption".to_string());
            }
            Ok(())
        }

        #[test]
        fn second_sigint_escapes_blocked_interruption_diagnostics() -> Result<(), String> {
            use std::io::Write;
            let _serial = SUBREAPER.lock().map_err(|e| e.to_string())?;
            let mut reaper = Reaper::new()?;
            let fixture = setup("second-sigint")?;
            let config = fixture.root.join("ripr.toml");
            let text = fs::read_to_string(&config).map_err(|e| e.to_string())?;
            write(
                &config,
                &text.replace("timeout_ms = 1000", "timeout_ms = 30000"),
            )?;
            let (reader, writer) = nix::unistd::pipe().map_err(|e| e.to_string())?;
            let capacity = nix::fcntl::fcntl(&writer, nix::fcntl::FcntlArg::F_SETPIPE_SZ(4096))
                .map_err(|e| e.to_string())?;
            let mut writer = fs::File::from(writer);
            writer
                .write_all(&vec![
                    b'x';
                    usize::try_from(capacity).map_err(|e| e.to_string())?
                ])
                .map_err(|e| e.to_string())?;
            let _unread = reader;
            let mut running =
                start_attempt_with_stderr(&fixture, "force", "partial", Some(Stdio::from(writer)))?;
            let (producer, tmp) = running.wait_ready(&fixture)?;
            reaper.producer = Some(pid(producer)?);
            if fs::read(&tmp).map_err(|e| e.to_string())? != PARTIAL.as_bytes() {
                return Err("force control missing partial witness".to_string());
            }
            if nix::unistd::getpgid(Some(pid(producer)?)).map_err(|e| e.to_string())?
                != pid(running.child.id())?
            {
                return Err("force exporter group mismatch".to_string());
            }
            killpg(pid(running.child.id())?, Signal::SIGINT).map_err(|e| e.to_string())?;
            wait_blocked(&mut running.child, "pipe_write")?;
            if primary_exists(producer)? {
                return Err(
                    "first SIGINT did not reap producer before diagnostic block".to_string()
                );
            }
            native_interrupt(&mut running.child)?;
            running.settled = true;
            if fs::metadata(running.marker.with_extension("stdout"))
                .map_err(|e| e.to_string())?
                .len()
                != 0
            {
                return Err("forced interruption emitted stdout".to_string());
            }
            Ok(())
        }

        #[test]
        fn library_cli_retains_native_signal_policy() -> Result<(), String> {
            const CHILD: &str = "RIPR_7618_LIBRARY_SIGNAL_CHILD";
            if let Ok(mode) = std::env::var(CHILD) {
                let observed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let handler = if mode == "caller" {
                    Some(
                        signal_hook::flag::register(signal_hook::consts::SIGINT, observed.clone())
                            .map_err(|e| e.to_string())?,
                    )
                } else {
                    None
                };
                let fixture = Fixture::new("library-signal-policy")?;
                ripr::cli::run(vec![
                    "ripr".to_string(),
                    "check".to_string(),
                    "--root".to_string(),
                    fixture.root.display().to_string(),
                    "--diff".to_string(),
                    fixture.base.join("ge12.diff").display().to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                ])
                .map_err(|e| e.to_string())?;
                // Isolated wrong-policy control: unregistering a signal-hook
                // flag leaves an empty OS handler, unlike the default policy.
                if mode == "swallowed" {
                    let bad =
                        signal_hook::flag::register(signal_hook::consts::SIGINT, observed.clone())
                            .map_err(|e| e.to_string())?;
                    signal_hook::low_level::unregister(bad);
                }
                raise(Signal::SIGINT).map_err(|e| e.to_string())?;
                let Some(handler) = handler else {
                    return Err(
                        "default native SIGINT was swallowed after ordinary cli::run".to_string(),
                    );
                };
                signal_hook::low_level::unregister(handler);
                if !observed.load(Ordering::SeqCst) {
                    return Err("library CLI displaced the caller's signal policy".to_string());
                }
                return Ok(());
            }
            let test = "managed_producer::interruption::library_cli_retains_native_signal_policy";
            for mode in ["caller", "native"] {
                let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                let mut command = owned_test_command(&executable);
                let fixture = Fixture::new("library-signal-controller")?;
                let capture = fixture.base.join("child.stderr");
                command
                    .args(["--exact", test, "--nocapture"])
                    .env(CHILD, mode)
                    .stdout(
                        fs::File::create(fixture.base.join("child.stdout"))
                            .map_err(|e| e.to_string())?,
                    )
                    .stderr(fs::File::create(&capture).map_err(|e| e.to_string())?);
                let mut child =
                    ripr::process_owner::OwnedProcess::spawn(command).map_err(|e| e.to_string())?;
                let started = std::time::Instant::now();
                let status = loop {
                    if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                        break status;
                    }
                    if started.elapsed() > Duration::from_secs(5) {
                        child.terminate_tree()?;
                        return Err("library signal child exceeded5s".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                };
                if (mode == "caller" && !status.success())
                    || (mode == "native" && status.signal() != Some(2))
                {
                    return Err(format!(
                        "library signal child displaced caller SIGINT policy: {status:?}, {}",
                        fs::read_to_string(&capture).map_err(|e| e.to_string())?
                    ));
                }
            }
            Ok(())
        }
    }
}

// Seam-inventory layers (#17995). `ripr check --format repo-exposure-json`
// without a diff runs the classified walk, which writes the seam-facts,
// compact-classified and corpus-fingerprint layers; a lowered shard ceiling
// makes the same walk publish the sharded generation paths instead of single
// entries. Park/restore of a single entry into a generation
// (`park_competing_single_entry`) needs a store that already holds the single
// entry under the same key when a sharded publish starts; no command line
// reaches that state without a competing writer, so it stays covered by the
// store unit tests rather than by this built-binary suite.

/// The cold reference for `mode` and `format` on `fixture` itself, taken from
/// an empty cache and with the written layers asserted so a reference that
/// skipped the seam layers cannot stand in for one that wrote them. The result
/// embeds a content digest over the fixture path, so the reference must come
/// from the same fixture the later runs use; the cache is left empty again.
fn seam_cold_reference(fixture: &Fixture, mode: SeamMode, format: &str) -> Result<Vec<u8>, String> {
    let _ = fs::remove_dir_all(&fixture.cache);
    let cold = fixture.seam_result(mode, format)?;
    if format == SEAM_FORMAT {
        fixture.record_cold_layers(mode)?;
    }
    let _ = fs::remove_dir_all(&fixture.cache);
    Ok(cold)
}

#[test]
fn seam_inventory_writes_every_layer_in_both_publication_shapes() -> Result<(), String> {
    let fixture = Fixture::new_seam("seam-layers")?;
    for mode in SeamMode::BOTH {
        let _ = fs::remove_dir_all(&fixture.cache);
        let cold = fixture.seam_result(mode, SEAM_FORMAT)?;
        fixture.record_cold_layers(mode)?;
        same_result(
            &format!("{mode:?} warm"),
            &cold,
            &fixture.seam_result(mode, SEAM_FORMAT)?,
        )?;
        // Single and sharded publication must not change the analysis.
        let other = if mode == SeamMode::Single {
            SeamMode::Sharded
        } else {
            SeamMode::Single
        };
        let _ = fs::remove_dir_all(&fixture.cache);
        same_result(
            &format!("{mode:?} against {other:?}"),
            &cold,
            &fixture.seam_result(other, SEAM_FORMAT)?,
        )?;
    }
    Ok(())
}

#[test]
fn corrupt_seam_layers_never_change_the_result() -> Result<(), String> {
    let corruptions: [(&str, Corruption); 4] = [
        ("truncated", |path| {
            let bytes = fs::read(path)?;
            fs::write(path, &bytes[..bytes.len() / 2])
        }),
        ("garbage", |path| fs::write(path, b"{\"schema\":")),
        ("empty", |path| fs::write(path, b"")),
        ("non-utf8", |path| fs::write(path, [0xff, 0xfe, 0x00, 0x80])),
    ];
    let fixture = Fixture::new_seam("corrupt-seam")?;
    for mode in SeamMode::BOTH {
        let cold = seam_cold_reference(&fixture, mode, SEAM_FORMAT)?;
        let cold_summary = seam_cold_reference(&fixture, mode, SEAM_SUMMARY_FORMAT)?;
        same_result("warm", &cold, &fixture.seam_result(mode, SEAM_FORMAT)?)?;
        for (label, corrupt) in corruptions {
            // Re-warm so every mode starts from the same intact entries.
            fixture.seam_result(mode, SEAM_FORMAT)?;
            fixture.assert_seam_layers_written(mode);
            for path in fixture.cache_files() {
                corrupt(&path).map_err(|error| format!("{label}: {}: {error}", path.display()))?;
            }
            let label = format!("{mode:?} {label}");
            // The summary reads the full classified family the corruption
            // just damaged (#18294).
            same_result(
                &format!("{label}, summary"),
                &cold_summary,
                &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
            )?;
            same_result(&label, &cold, &fixture.seam_result(mode, SEAM_FORMAT)?)?;
            same_result(
                &format!("{label}, second rerun"),
                &cold,
                &fixture.seam_result(mode, SEAM_FORMAT)?,
            )?;
        }
        // Recovery rewrites every layer.
        fixture.assert_seam_layers_written(mode);
    }
    Ok(())
}

#[test]
fn terminated_seam_runs_leave_layers_every_later_run_agrees_with() -> Result<(), String> {
    let fixture = Fixture::new_seam("terminated-seam")?;
    for mode in SeamMode::BOTH {
        let cold = seam_cold_reference(&fixture, mode, SEAM_FORMAT)?;
        let cold_summary = seam_cold_reference(&fixture, mode, SEAM_SUMMARY_FORMAT)?;
        // Prove the sweep's own fixture writes the layers before killing it.
        fixture.seam_result(mode, SEAM_FORMAT)?;
        fixture.assert_seam_layers_written(mode);

        let mut interrupted = 0usize;
        for delay_micros in [0u64, 1_000, 10_000, 30_000, 60_000, 100_000, 160_000] {
            fs::remove_dir_all(&fixture.cache).map_err(|e| e.to_string())?;
            let mut command = fixture.seam_command(mode, SEAM_FORMAT);
            command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .env(TERMINATED_CHILD_PROFILE_ENV, TERMINATED_CHILD_PROFILE);
            let (status, writer) = terminate_tree_after_with_pid(command, delay_micros)?;
            let interrupted_compact = if status.success() {
                None
            } else {
                interrupted += 1;
                fixture.interrupted_compact(mode, writer)?
            };
            let label = format!("{mode:?} terminated after {delay_micros}us");
            same_result(&label, &cold, &fixture.seam_result(mode, SEAM_FORMAT)?)?;
            same_result(
                &format!("{label}, second rerun"),
                &cold,
                &fixture.seam_result(mode, SEAM_FORMAT)?,
            )?;
            // A kill between the classified and compact-classified publishes
            // leaves only the former, and a warm classified run does not
            // republish the latter. The summary must agree with its own cold
            // result whichever layers survive.
            same_result(
                &format!("{label}, summary"),
                &cold_summary,
                &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
            )?;
            // A run interrupted between the classified and compact-classified
            // publishes leaves the latter unpublished, and since #18294 the
            // summary no longer republishes it (it reads the full family), so
            // the compact layer is not required here. Every other layer is.
            fixture.assert_seam_layers_written_with(mode, interrupted_compact.as_deref());
        }
        assert!(
            interrupted > 0,
            "{mode:?}: no run was interrupted before it exited; the sweep proved nothing"
        );
    }
    Ok(())
}

/// Alter only one hex digit, preserving field order and formatting.
#[cfg(debug_assertions)]
fn changed_digest(original: &[u8]) -> Result<Vec<u8>, String> {
    let value: serde_json::Value = serde_json::from_slice(original).map_err(|e| e.to_string())?;
    let digest = value["payload_digest"]
        .as_str()
        .ok_or("no payload digest")?;
    let text = std::str::from_utf8(original).map_err(|e| e.to_string())?;
    let start = text.find(digest).ok_or("digest absent from file")? + "sha256:".len();
    let mut changed = original.to_vec();
    let digit = changed.get_mut(start).ok_or("short digest")?;
    *digit = if *digit == b'0' { b'1' } else { b'0' };
    Ok(changed)
}

#[test]
#[cfg(debug_assertions)]
fn interrupted_compact_manifest_leaves_shards_that_no_warm_run_needs() -> Result<(), String> {
    let fixture = Fixture::new_seam("manifest-window")?;
    let mode = SeamMode::Sharded;
    let cold_summary = seam_cold_reference(&fixture, mode, SEAM_SUMMARY_FORMAT)?;
    let cold = fixture.seam_result(mode, SEAM_FORMAT)?;
    fixture.record_cold_layers(mode)?;
    let expected = &fixture
        .cold_sharded
        .get()
        .ok_or("no cold inventory")?
        .compact;
    let manifest = expected.manifest.clone();
    let published = fixture.layer_entries(COMPACT_SHARDED);
    let shard = published
        .iter()
        .find(|p| p.ends_with("shard-00000.json"))
        .ok_or("no first shard")?;
    write(shard, "{")?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&[])));
    fs::remove_file(shard).map_err(|e| e.to_string())?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&[])));
    fs::remove_dir_all(&fixture.cache).map_err(|e| e.to_string())?;
    let writer = terminate_tree_in_publish_window(
        fixture.seam_command(mode, SEAM_FORMAT),
        &fixture.base.join("hit"),
        Some(&manifest),
    )?;
    assert!(!manifest.exists());
    assert_eq!(
        stranded_atomic_temps_in(manifest.parent().ok_or("no key directory")?).len(),
        1
    );
    let before = fixture
        .interrupted_compact(mode, writer)?
        .ok_or("no interrupted generation")?;
    // The manifest temp appears only after *all* shards have been written.
    // Arbitrary delay kills above may instead leave a verified subset.
    let complete = |files: &[CacheFile]| {
        files.len() == expected.shards.len()
            && files
                .iter()
                .zip(&expected.shards)
                .all(|((path, bytes), (name, cold))| {
                    path.file_name() == name.file_name() && bytes == cold
                })
    };
    assert!(complete(&before), "incomplete manifest-window inventory");
    same_result(
        "interrupted",
        &cold,
        &fixture.seam_result(mode, SEAM_FORMAT)?,
    )?;
    same_result("warm", &cold, &fixture.seam_result(mode, SEAM_FORMAT)?)?;
    same_result(
        "summary",
        &cold_summary,
        &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
    )?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&[])));
    fixture.assert_seam_layers_written_with(mode, Some(&before));

    // A real subset is allowed by the arbitrary-delay check alone.
    let (last, original) = before.last().ok_or("no final shard")?;
    fs::remove_file(last).map_err(|e| e.to_string())?;
    let subset = fixture
        .interrupted_compact(mode, writer)?
        .ok_or("missing subset")?;
    assert_eq!(subset.len() + 1, before.len());
    assert!(!complete(&subset));
    fs::write(last, original).map_err(|e| e.to_string())?;
    fixture.assert_seam_layers_written_with(mode, Some(&before));

    // An unrelated generation or changed bytes cannot borrow the exception.
    let (shard, bytes) = before.first().ok_or("no loose shard")?;
    assert!(
        matches!(fixture.interrupted_compact(mode, writer.wrapping_add(1)), Err(message) if message.starts_with("unrelated generation"))
    );
    // Move the genuine shards together. The PID alone is insufficient.
    let generation = shard.parent().ok_or("missing generation")?;
    for suffix in [
        "not-a-generated-id",
        "0012-0",
        "1-2-extra",
        "0-18446744073709551616",
    ] {
        let malformed = generation.with_file_name(format!("g{writer}-{suffix}"));
        fs::rename(generation, &malformed).map_err(|e| e.to_string())?;
        assert!(
            matches!(fixture.interrupted_compact(mode, writer), Err(message) if message.starts_with("unrelated generation"))
        );
        fs::rename(&malformed, generation).map_err(|e| e.to_string())?;
    }
    fixture.assert_seam_layers_written_with(mode, Some(&before));
    let stale = manifest.with_file_name("g-stale").join("shard-00000.json");
    fs::create_dir_all(stale.parent().ok_or("no stale directory")?).map_err(|e| e.to_string())?;
    fs::copy(shard, &stale).map_err(|e| e.to_string())?;
    assert!(
        matches!(fixture.interrupted_compact(mode, writer), Err(message) if message.starts_with("unrelated generation"))
    );
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&before)));
    fs::remove_file(stale).map_err(|e| e.to_string())?;
    write(shard, "{")?;
    assert!(
        matches!(fixture.interrupted_compact(mode, writer), Err(message) if message.starts_with("stale or damaged interrupted shard"))
    );
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&before)));
    fs::write(shard, bytes).map_err(|e| e.to_string())?;
    write(&manifest, "{")?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, Some(&before)));

    fs::remove_dir_all(&fixture.cache).map_err(|e| e.to_string())?;
    same_result(
        "cold rebuild",
        &cold,
        &fixture.seam_result(mode, SEAM_FORMAT)?,
    )?;
    fixture.assert_seam_layers_written(mode);
    same_result(
        "rebuilt summary",
        &cold_summary,
        &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
    )?;
    fixture.assert_seam_layers_written(mode);
    // A matching cold result cannot vouch for an unread compact manifest.
    let pristine = fs::read(&manifest).map_err(|e| e.to_string())?;
    let files = fixture.cache_snapshot()?;
    let changed = changed_digest(&pristine)?;
    fs::write(&manifest, &changed).map_err(|e| e.to_string())?;
    let after = fixture.cache_snapshot()?;
    assert_eq!(files.len(), after.len());
    assert!(
        files
            .iter()
            .all(|file| file.0 == manifest || after.contains(file))
    );
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));
    same_result(
        "summary with damaged compact digest",
        &cold_summary,
        &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
    )?;
    assert_eq!(fs::read(&manifest).map_err(|e| e.to_string())?, changed);
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));
    fs::write(&manifest, pristine).map_err(|e| e.to_string())?;
    fixture.assert_seam_layers_written(mode);
    let key = manifest.parent().ok_or("no rebuilt key")?;
    let foreign = key.with_file_name("foreign-cache-key");
    fs::rename(key, &foreign).map_err(|e| e.to_string())?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));
    fs::rename(&foreign, key).map_err(|e| e.to_string())?;
    let rebuilt = fixture
        .layer_entries(COMPACT_SHARDED)
        .into_iter()
        .find(|p| p.ends_with("shard-00000.json"))
        .ok_or("missing rebuilt shard")?;
    let original = fs::read(&rebuilt).map_err(|e| e.to_string())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&original).map_err(|e| e.to_string())?;
    value["classified_seams"] = serde_json::json!(false);
    fs::write(
        &rebuilt,
        serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));

    fs::write(&rebuilt, changed_digest(&original)?).map_err(|e| e.to_string())?;
    assert!(!fixture.valid_sharded_layer(COMPACT_SHARDED, None));
    fs::write(rebuilt, original).map_err(|e| e.to_string())?;
    fixture.assert_seam_layers_written(mode);
    Ok(())
}

/// One publish-window kill of a seam-layer write. The hook fires on the first
/// atomic publish of the run, and a warm run first refreshes a build-use
/// marker and the corpus fingerprint, so the test makes those two best-effort
/// writes fail (a plain file where each needs a directory) and removes only
/// the layers under test. The first publish left is then that layer's.
#[cfg(debug_assertions)]
struct SeamWindowKill {
    label: &'static str,
    mode: SeamMode,
    format: &'static str,
    /// Layers removed after the warm run so the interrupted run republishes them.
    republished: &'static [&'static str],
    /// Make the fingerprint write fail so the kill reaches the layer after it.
    block_fingerprint: bool,
    /// The layer whose publish the kill must land in.
    interrupted_layer: &'static str,
}

#[cfg(debug_assertions)]
#[test]
fn seam_layer_publish_window_kill_strands_a_temp_and_later_runs_still_match_cold()
-> Result<(), String> {
    let kills = [
        SeamWindowKill {
            label: "corpus fingerprint",
            mode: SeamMode::Single,
            format: SEAM_FORMAT,
            republished: &["repo-corpus-fingerprint"],
            block_fingerprint: false,
            interrupted_layer: "repo-corpus-fingerprint",
        },
        SeamWindowKill {
            label: "seam facts",
            mode: SeamMode::Single,
            format: SEAM_FORMAT,
            republished: &["repo-seam-facts", "repo-compact-classified-seams"],
            block_fingerprint: true,
            interrupted_layer: "repo-seam-facts",
        },
        // Since #18294 (#18373) no production format reads the compact layer:
        // the summary reads the full classified family. Only a cold classified
        // walk still publishes it, after the seam-facts layer, so its window
        // is reached by a cold `repo-exposure-json` run whose seam-facts
        // publish is not paused.
        SeamWindowKill {
            label: "compact classified",
            mode: SeamMode::Single,
            format: SEAM_FORMAT,
            republished: &["repo-seam-facts", "repo-compact-classified-seams"],
            block_fingerprint: true,
            interrupted_layer: "repo-compact-classified-seams",
        },
        SeamWindowKill {
            label: "sharded seam facts generation",
            mode: SeamMode::Sharded,
            format: SEAM_FORMAT,
            republished: &[
                "repo-seam-facts-sharded",
                "repo-compact-classified-seams-sharded",
            ],
            block_fingerprint: true,
            interrupted_layer: "repo-seam-facts-sharded",
        },
        SeamWindowKill {
            label: "sharded compact classified generation",
            mode: SeamMode::Sharded,
            format: SEAM_FORMAT,
            republished: &[
                "repo-seam-facts-sharded",
                "repo-compact-classified-seams-sharded",
            ],
            block_fingerprint: true,
            interrupted_layer: "repo-compact-classified-seams-sharded",
        },
    ];
    // No corpus fingerprint is written off Unix, so there is no window to hit.
    for kill in kills
        .into_iter()
        .filter(|kill| cfg!(unix) || kill.interrupted_layer != "repo-corpus-fingerprint")
    {
        let SeamWindowKill {
            label,
            mode,
            format,
            republished,
            block_fingerprint,
            interrupted_layer,
        } = kill;
        let fixture = Fixture::new_seam("window-seam")?;
        let cold = seam_cold_reference(&fixture, mode, format)?;
        let cold_summary = seam_cold_reference(&fixture, mode, SEAM_SUMMARY_FORMAT)?;
        fixture.seam_result(mode, SEAM_FORMAT)?;
        fixture.assert_seam_layers_written(mode);

        for layer in republished {
            fs::remove_dir_all(fixture.cache.join(layer)).map_err(|error| error.to_string())?;
        }
        let build_use = fixture.cache.join("repo-file-facts/.build-use");
        let fingerprint_dir = fixture.cache.join("repo-corpus-fingerprint");
        let mut blocked = vec![build_use];
        if block_fingerprint {
            blocked.push(fingerprint_dir);
        }
        for path in &blocked {
            let _ = fs::remove_dir_all(path);
            write(path, "blocks the directory this best-effort write needs")?;
        }

        let marker = fixture.base.join("window.marker");
        let layer_dir = fixture.cache.join(interrupted_layer);
        // Pause only a publish into the layer under test: a cold classified
        // walk publishes several layers in sequence, and the first would
        // otherwise take every pause.
        terminate_tree_in_publish_window(
            fixture.seam_command(mode, format),
            &marker,
            Some(&layer_dir),
        )
        .map_err(|error| format!("{label}: {error}"))?;
        let stranded: Vec<PathBuf> = fixture
            .cache_files()
            .into_iter()
            .filter(|path| {
                path.starts_with(&layer_dir)
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            name.starts_with(".ripr-atomic-") && name.ends_with(".tmp")
                        })
            })
            .collect();
        assert!(
            !stranded.is_empty(),
            "{label}: the kill did not land in the {interrupted_layer} publish window"
        );
        assert!(
            fixture.layer_entries(interrupted_layer).is_empty(),
            "{label}: {interrupted_layer} holds a published entry although its publish was interrupted"
        );

        for path in &blocked {
            fs::remove_file(path).map_err(|error| error.to_string())?;
        }
        same_result(
            &format!("{label}: after a publish-window kill"),
            &cold,
            &fixture.seam_result(mode, format)?,
        )?;
        same_result(
            &format!("{label}: after a publish-window kill, second rerun"),
            &cold,
            &fixture.seam_result(mode, format)?,
        )?;
        // The summary reads the full family, so it agrees with its own cold
        // result whichever layers the interruption left.
        same_result(
            &format!("{label}: summary after a publish-window kill"),
            &cold_summary,
            &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
        )?;
        // A warm classified run does not republish the compact layer, so an
        // interruption inside its window leaves it unpublished (#18294: no
        // production reader needs it); every other layer must be complete.
        fixture.assert_seam_layers_written_with(
            mode,
            interrupted_layer
                .starts_with("repo-compact-classified-seams")
                .then_some(&[]),
        );
    }
    Ok(())
}

#[test]
fn concurrent_seam_runs_on_one_cache_agree_with_the_cold_result() -> Result<(), String> {
    let fixture = Fixture::new_seam("concurrent-seam")?;
    for mode in SeamMode::BOTH {
        let cold = seam_cold_reference(&fixture, mode, SEAM_FORMAT)?;
        let cold_summary = seam_cold_reference(&fixture, mode, SEAM_SUMMARY_FORMAT)?;
        for round in 0..2 {
            // Every round races over an empty cache.
            let _ = fs::remove_dir_all(&fixture.cache);
            // Full and summary runs race over the same cold layers, so the
            // classified writer and the compact-classified writer overlap.
            let results: Vec<(bool, Result<Vec<u8>, String>)> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..6)
                    .map(|index| {
                        let summary = index % 3 == 2;
                        let fixture = &fixture;
                        let handle = scope.spawn(move || {
                            fixture.seam_result(
                                mode,
                                if summary {
                                    SEAM_SUMMARY_FORMAT
                                } else {
                                    SEAM_FORMAT
                                },
                            )
                        });
                        (summary, handle)
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|(summary, handle)| {
                        let result = handle
                            .join()
                            .unwrap_or_else(|_| Err("run thread panicked".to_string()));
                        (summary, result)
                    })
                    .collect()
            });
            for (summary, result) in results {
                let bytes = result.map_err(|error| format!("{mode:?} round {round}: {error}"))?;
                same_result(
                    &format!("{mode:?} round {round}"),
                    if summary { &cold_summary } else { &cold },
                    &bytes,
                )?;
            }
            let stranded = fixture.stranded_temp_files();
            assert!(
                stranded.is_empty(),
                "{mode:?} round {round}: stranded temporary files: {stranded:?}"
            );
            // Snapshot the layers the race left before any rerun, because a
            // rerun silently repairs a malformed or missing entry.
            fixture.assert_seam_layers_written(mode);
            let raced = fixture.cache_snapshot()?;
            same_result(
                &format!("{mode:?} round {round}, post-race rerun"),
                &cold,
                &fixture.seam_result(mode, SEAM_FORMAT)?,
            )?;
            same_result(
                &format!("{mode:?} round {round}, post-race summary rerun"),
                &cold_summary,
                &fixture.seam_result(mode, SEAM_SUMMARY_FORMAT)?,
            )?;
            let rerun = fixture.cache_snapshot()?;
            let mut changed: Vec<&PathBuf> = raced
                .iter()
                .filter(|entry| !rerun.contains(entry))
                .map(|(path, _)| path)
                .chain(
                    rerun
                        .iter()
                        .filter(|entry| !raced.contains(entry))
                        .map(|(path, _)| path),
                )
                .collect();
            changed.sort();
            changed.dedup();
            assert!(
                changed.is_empty(),
                "{mode:?} round {round}: a warm rerun rewrote or added entries the race left: {changed:?}"
            );
        }
    }
    Ok(())
}
