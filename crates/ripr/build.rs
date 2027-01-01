//! Records which commit this `ripr` binary was built from.
//!
//! Emits `RIPR_BUILD_COMMIT` (a full commit id, or empty when unknown) and
//! `RIPR_BUILD_COMMIT_DIRTY` (`true` or `false`) for `ripr --version` and
//! `ripr doctor`. Sources, in order:
//!
//! 1. `.cargo_vcs_info.json`, which `cargo package` writes into every packaged
//!    crate. A crates.io install or an unpacked `.crate` has no `.git`, so this
//!    is its only commit record. A publish-stage package (#14198) is recorded
//!    dirty; its `.ripr-publish-stage` marker naming the same commit makes it
//!    that commit, clean.
//! 2. The enclosing Git checkout, but only when it tracks this manifest. A
//!    crate unpacked inside some unrelated repository must not borrow that
//!    repository's HEAD.
//!
//! The checkout commit is the commit the build ran at. A release-profile
//! build, and any build whose inputs differ from that commit, re-runs when
//! `HEAD` moves. A clean dev or test build does not (#19433): Cargo recompiles
//! the whole crate whenever this script re-runs, whatever it prints, so
//! following `HEAD` there cost a full `ripr` build for every commit that
//! changed no input. Such a build keeps the commit it was built at until an
//! input file changes on disk, so the binary's bytes are always that
//! commit's. After commits that change no input, the inputs at `HEAD` are the
//! same; after a ref is moved without touching the files (`git reset --soft`,
//! an amend), `HEAD` may differ and the binary still names where it was
//! built. Touching `build.rs` re-stamps it.
//!
//! Anything else leaves the commit empty: unknown is reported as unknown,
//! never guessed. Both variables are always emitted so an ambient environment
//! variable of the same name cannot stand in for the record.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "src/build_commit_record.rs"]
mod build_commit_record;
#[path = "src/build_compiler_record.rs"]
mod build_compiler_record;

use build_commit_record::{
    PUBLISH_STAGE_MARKER, is_full_commit_id, parse_cargo_vcs_info, publish_stage_identity,
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/build_compiler_record.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    select_lib_test_areas();
    // The packed Linux readers hash hundreds of integration harnesses.
    // Leave library tests, the CLI, other profiles and extracted packages alone.
    println!("cargo:rerun-if-env-changed=RIPR_PACKED_TESTS_ROOT");
    if let Some(root) = std::env::var_os("RIPR_PACKED_TESTS_ROOT")
        && Path::new(&root).is_absolute()
        && std::env::var_os("CARGO_MANIFEST_DIR") == Some(root)
        && std::env::var("TARGET").as_deref() == Ok("x86_64-unknown-linux-gnu")
        && std::env::var("PROFILE").as_deref() == Ok("debug")
        && fs::read_dir("tests").is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                entry.file_name().to_str().is_some_and(|name| {
                    !name.starts_with('.') && name.ends_with(".rs") && entry.path().is_file()
                })
            })
        })
    {
        println!("cargo:rustc-link-arg-tests=-Wl,-s");
    }
    // Cargo passes its resolved compiler, including build.rustc selection.
    // The scoreboard consumes this record from Cargo's build-script-executed
    // JSON, which also retains the record for up-to-date build artifacts.
    // https://doc.rust-lang.org/cargo/reference/environment-variables.html
    // https://doc.rust-lang.org/cargo/reference/external-tools.html
    println!(
        "cargo:rustc-env={}={}",
        build_compiler_record::ENV,
        compiler_record().unwrap_or_default()
    );
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR");
    let is_release = std::env::var("PROFILE").as_deref() == Ok("release");
    let identity = manifest_dir.as_deref().map(Path::new).and_then(|dir| {
        let vcs_info = dir.join(".cargo_vcs_info.json");
        if vcs_info.is_file() {
            println!("cargo:rerun-if-changed=.cargo_vcs_info.json");
            let marker_path = dir.join(PUBLISH_STAGE_MARKER);
            let marker = fs::read_to_string(&marker_path).ok();
            if marker.is_some() {
                println!("cargo:rerun-if-changed={PUBLISH_STAGE_MARKER}");
            }
            fs::read_to_string(vcs_info)
                .ok()
                .and_then(|text| parse_cargo_vcs_info(&text))
                .map(|(commit, dirty)| publish_stage_identity(commit, dirty, marker.as_deref()))
        } else {
            checkout_identity(dir, is_release)
        }
    });
    let (commit, dirty) = identity.unwrap_or_default();
    // A commit identifies a clean build's code. A dirty or commit-less build
    // is identified by its sources instead, so persisted analysis caches
    // never serve one such build's results to another. Skip the 58+ MB source
    // digest on non-release profiles (dev/test), where `build_identity` falls
    // back to a per-process identity.
    let source_digest = if is_release && (commit.is_empty() || dirty) {
        manifest_dir
            .as_deref()
            .map(Path::new)
            .and_then(source_digest)
            .unwrap_or_default()
    } else {
        String::new()
    };
    println!("cargo:rustc-env=RIPR_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=RIPR_BUILD_COMMIT_DIRTY={dirty}");
    println!("cargo:rustc-env=RIPR_BUILD_SOURCE_DIGEST={source_digest}");
}

fn compiler_record() -> Option<String> {
    let compiler = std::env::var_os("RUSTC").filter(|path| !path.is_empty())?;
    let output = Command::new(compiler)
        .arg("-vV")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() > 8192 {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let field = |name: &str| {
        let mut matches = text.lines().filter_map(|line| line.strip_prefix(name));
        let value = matches.next()?.trim();
        (matches.next().is_none()).then_some(value)
    };
    let record = format!(
        "rustc-v1|{}|{}|{}|{}",
        field("release: ")?,
        field("commit-hash: ")?,
        field("host: ")?,
        field("LLVM version: ")?,
    );
    build_compiler_record::parse(&record)?;
    Some(record)
}

/// FNV-1a over the crate sources and the nearest workspace manifest and
/// lockfile: each file's path relative to that workspace root, its length and
/// its bytes, in sorted path order. `None` when any input cannot be read, so
/// an unreadable source never yields a digest that another build could share.
fn source_digest(dir: &Path) -> Option<String> {
    let root = dir
        .ancestors()
        .find(|ancestor| ancestor.join("Cargo.lock").is_file())
        .unwrap_or(dir);
    let mut files = Vec::new();
    for source in source_inputs(dir) {
        let path = dir.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        collect_files(&path, &mut files)?;
    }
    for input in ["Cargo.toml", "Cargo.lock"] {
        let path = root.join(input);
        if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            files.push(path);
        }
    }
    files.sort();
    files.dedup();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for file in &files {
        let bytes = fs::read(file).ok()?;
        let relative = file.strip_prefix(root).unwrap_or(file);
        feed(relative.to_string_lossy().replace('\\', "/").as_bytes());
        feed(&[0]);
        feed(&(bytes.len() as u64).to_le_bytes());
        feed(&bytes);
    }
    Some(format!("{hash:016x}"))
}

fn collect_files(path: &Path, files: &mut Vec<PathBuf>) -> Option<()> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.is_file() {
        files.push(path.to_path_buf());
    } else if metadata.is_dir() {
        for entry in fs::read_dir(path).ok()? {
            collect_files(&entry.ok()?.path(), files)?;
        }
    }
    Some(())
}

/// Crate sources that decide whether the built binary differs from the
/// commit, relative to the manifest directory.
fn source_inputs(dir: &Path) -> Vec<&'static str> {
    let mut inputs = vec!["src", "Cargo.toml", "build.rs", "vendor"];
    // Source builds use the path dependency; packaged manifests use the
    // versioned registry dependency recorded by Cargo.
    let contract_manifest = "../ripr-contract/Cargo.toml";
    if !dir.join(".cargo_vcs_info.json").is_file() && dir.join(contract_manifest).is_file() {
        inputs.extend([contract_manifest, "../ripr-contract/src"]);
    }
    inputs
}

/// Repository-root Cargo inputs a workspace member inherits: the package
/// version, lints and profiles, the lockfile, and Cargo configuration.
const WORKSPACE_INPUTS: [&str; 3] = ["Cargo.toml", "Cargo.lock", ".cargo"];

/// Whether a build re-runs when the checkout's `HEAD` moves (#19433).
///
/// A release build always does, so a released binary names the commit it was
/// built at. A build whose inputs differ from the commit does too, so
/// committing those edits re-stamps it clean instead of leaving it marked
/// dirty. A clean dev or test build does not: it keeps the commit it was
/// built at until an input changes.
fn follows_head(is_release: bool, dirty: bool) -> bool {
    is_release || dirty
}

fn checkout_identity(dir: &Path, is_release: bool) -> Option<(String, bool)> {
    git(dir, &["ls-files", "--error-unmatch", "--", "Cargo.toml"])?;
    let commit = git(dir, &["rev-parse", "--verify", "HEAD"])?;
    if !is_full_commit_id(&commit) {
        return None;
    }
    let sources = source_inputs(dir);
    let top_inputs: Vec<String> = WORKSPACE_INPUTS
        .iter()
        .map(|input| format!(":(top){input}"))
        .collect();
    let has_changes = |command: &[&str]| {
        let mut args = command.to_vec();
        args.push("--");
        args.extend(sources.iter().copied());
        args.extend(top_inputs.iter().map(String::as_str));
        git(dir, &args).map(|names| !names.is_empty())
    };
    // Cargo compiles the files on disk. If an edit is staged and the file
    // restored to the commit, unstaging it can change `git status` without
    // touching any build input. Watching the index would rebuild even for
    // staging unrelated docs (#19433).
    let tracked = has_changes(&[
        "--no-optional-locks",
        "diff",
        "--name-only",
        // Override diff.relative so the workspace and sibling contract count.
        "--no-relative",
        "--no-ext-diff",
        "--no-textconv",
        &commit,
    ]);
    // A diff alone misses new sources and unresolved merges whose files
    // happen to match the commit. Either failed query leaves the identity
    // unknown and keeps the refs watched for a retry.
    let other = has_changes(&["ls-files", "--others", "--unmerged", "--exclude-standard"]);
    let dirty = tracked.zip(other).map(|(tracked, other)| tracked || other);

    // Always re-run when an input the dirty flag covers changes. Only
    // existing paths are emitted: Cargo treats a missing path as always
    // changed.
    let mut watched: Vec<PathBuf> = sources.iter().map(|source| dir.join(source)).collect();
    let top = git(dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    watched.extend(
        top.iter()
            .flat_map(|top| WORKSPACE_INPUTS.iter().map(move |input| top.join(input))),
    );
    if follows_head(is_release, dirty.unwrap_or(true)) {
        // A detached commit rewrites HEAD; a branch commit rewrites that
        // branch's loose ref; pack-refs rewrites packed-refs; a reftable
        // repository rewrites its table directory; every update of HEAD,
        // through a branch or not, appends to its reflog. Other branches'
        // refs are not watched, except while this branch has no loose ref:
        // then its nearest existing directory is, and branch changes under
        // it re-run the script too.
        watched.extend(
            ["HEAD", "logs/HEAD", "packed-refs", "reftable"]
                .into_iter()
                .filter_map(|name| git(dir, &["rev-parse", "--git-path", name]))
                .map(|path| dir.join(path)),
        );
        if let Some(branch) = git(dir, &["symbolic-ref", "-q", "HEAD"])
            && let Some(path) = git(dir, &["rev-parse", "--git-path", &branch])
        {
            // A packed-only branch has no loose ref, and one named
            // `topic/x` may have no `topic` directory either. The next
            // commit creates them inside the nearest directory that does
            // exist, so watch that one: the reflog can be turned off.
            let path = dir.join(path);
            watched.extend(
                path.ancestors()
                    .find(|path| path.exists())
                    .map(Path::to_path_buf),
            );
        }
    }
    for path in watched.iter().filter(|path| path.exists()) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    Some((commit, dirty?))
}

/// Run `git` in `dir` and return its trimmed stdout, or `None` when it cannot
/// run or exits nonzero. Inherited repository overrides (set inside Git hooks)
/// are cleared so the query describes this checkout.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|text| text.trim().to_string())
}

/// Environment variable naming the lib-test areas to compile (#17707).
const LIB_TEST_AREAS_ENV: &str = "RIPR_LIB_TEST_AREAS";

/// Opening of the first line of every area-gated lib test module file; the
/// area name and `"))]` follow. `xtask check-architecture` keeps the line and
/// its area in step with the file's path.
const LIB_TEST_AREA_GATE: &str = "#![cfg(not(ripr_lib_test_skip = \"";

/// Lets a low-memory build of the lib unit tests compile only some areas
/// (#17707). Unset or empty (ordinary builds and every hosted build except the
/// docs gate's two `docs/CI.md` contracts, #20606), nothing is emitted and
/// every test module compiles. Set to comma-separated module
/// paths such as `lsp` or `analysis::language::python`, it emits
/// `ripr_lib_tests` plus `ripr_lib_test_skip = "<area>"` for every gated area
/// no value names. A value names an area inside it (`analysis` selects every
/// `analysis::..` area) or an area containing it (`lsp::diagnostics` selects
/// `lsp`); `none` selects only the shared test helpers, which are not gated
/// and compile in every partial build. A value that selects no area is a
/// build error, never a silent empty selection.
fn select_lib_test_areas() {
    println!("cargo::rustc-check-cfg=cfg(ripr_lib_tests)");
    println!("cargo::rustc-check-cfg=cfg(ripr_lib_test_skip, values(any()))");
    println!("cargo:rerun-if-env-changed={LIB_TEST_AREAS_ENV}");
    let requested = std::env::var(LIB_TEST_AREAS_ENV).unwrap_or_default();
    let requested = requested
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if requested.is_empty() {
        return;
    }
    let src = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(|dir| Path::new(&dir).join("src"))
        .unwrap_or_default();
    println!("cargo:rerun-if-changed={}", src.display());
    let mut files = Vec::new();
    let mut known = Vec::new();
    if collect_files(&src, &mut files).is_some() {
        for file in files {
            if file.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let area = text
                .lines()
                .next()
                .and_then(|line| line.strip_prefix(LIB_TEST_AREA_GATE))
                .and_then(|rest| rest.strip_suffix("\"))]"));
            if let Some(area) = area {
                known.push(area.to_string());
            }
        }
    }
    known.sort();
    known.dedup();
    let within = |outer: &str, inner: &str| {
        inner == outer
            || inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with("::"))
    };
    let mut selected = Vec::new();
    for value in &requested {
        if *value == "none" {
            continue;
        }
        let matched = known
            .iter()
            .filter(|area| within(value, area) || within(area, value))
            .collect::<Vec<_>>();
        if matched.is_empty() {
            let head = value.split("::").next().unwrap_or_default();
            let mut hints = known
                .iter()
                .filter(|area| area.split("::").next() == Some(head))
                .map(String::as_str)
                .collect::<Vec<_>>();
            if hints.is_empty() {
                hints = known
                    .iter()
                    .filter_map(|area| area.split("::").next())
                    .collect();
                hints.dedup();
            }
            println!(
                "cargo::error={LIB_TEST_AREAS_ENV} value `{value}` names no lib test area; \
                 use a module path such as `lsp` or `analysis::language::python` \
                 (areas: {}), or `none`",
                hints.join(", ")
            );
            return;
        }
        selected.extend(matched);
    }
    selected.sort();
    selected.dedup();
    println!("cargo:rustc-cfg=ripr_lib_tests");
    // Skipping, not selecting: an area this scan misses still compiles.
    for area in known.iter().filter(|area| !selected.contains(area)) {
        println!("cargo:rustc-cfg=ripr_lib_test_skip=\"{area}\"");
    }
    let names = match selected.len() {
        0 => "no area".to_string(),
        1..=6 => selected
            .iter()
            .map(|area| area.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        count => format!(
            "{count} of {} areas ({}, ...)",
            known.len(),
            selected
                .iter()
                .take(3)
                .map(|area| area.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    println!(
        "cargo:warning=partial lib tests: {LIB_TEST_AREAS_ENV} compiles only shared test helpers \
         and {names}; unset it to build every lib test"
    );
}
