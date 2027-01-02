//! The source tree `ripr` is packaged and published from (#14198).
//!
//! crates.io refuses a `.crate` above its default 10 MiB upload limit. The
//! `include` list in `crates/ripr/Cargo.toml` already leaves out out-of-line
//! unit-test files, but about a third of the remaining source is inline
//! `#[cfg(test)] mod tests { .. }` blocks, and that share grows with every
//! test added.
//!
//! This stage is a temporary uploadability bridge, not the test/payload
//! boundary: the intended layout keeps tests in owner-local files that the
//! package rules exclude (see `docs/RELEASE.md`, Crate tarball contents). Until
//! then the package is built from a publish stage: a sparse local clone of
//! the workspace checked out at `HEAD`, holding the workspace members and the
//! root files, in which `crates/ripr/src` has each inline module whose
//! attributes include exactly `#[cfg(test)]` removed with its attributes and
//! doc comments. A build without `cfg(test)` never compiles such a module, so
//! the library, the binary and every feature build are the same with or
//! without it. The repository checkout keeps every test.
//!
//! Because the stage is a Git checkout of `HEAD`, `cargo package` still
//! records the source commit in `.cargo_vcs_info.json`, marked dirty by the
//! strip. The stage also writes [`PUBLISH_STAGE_MARKER`] holding that commit;
//! a dirty record whose commit equals the marker's is a publish-stage package,
//! which `build.rs` and the release gate identify by its commit
//! (`crates/ripr/src/build_commit_record.rs`).
//!
//! Since #20334 the stage also blanks the comments no reader of the published
//! crate can see (`publish_stage/comments.rs`): by 2026-12-24 the crate was
//! back within 1.5% of the limit with no inline test module left, and
//! comment-only lines were more than a quarter of the packaged source. Line
//! breaks are kept, so published line numbers equal the repository's.
//!
//! The transform is fail-closed: a file that does not parse before or after
//! the edit stops the stage, and the rehearsal then compiles the packaged
//! crate.

mod clean_inputs;
mod clone_path;
mod comments;
mod indentation;

use std::fs;
use std::path::Path;
use std::process::Command;

use ra_ap_syntax::ast::{self, HasAttrs};
use ra_ap_syntax::{AstNode, Edition, SourceFile, TextRange};
use sha2::Digest as _;

/// The crate whose inline test modules are stripped in the stage.
pub(crate) const STRIPPED_SOURCE_ROOT: &str = "crates/ripr/src";

/// The marker file, relative to the `ripr` package root, that names the
/// commit a publish stage was checked out at. Packaged by the `include` list.
pub(crate) const PUBLISH_STAGE_MARKER: &str = ".ripr-publish-stage";

/// Workspace directories checked out in the stage, besides the root files.
/// Cargo loads every member's manifest and targets, so all members are
/// checked out; nothing else is read.
const STAGED_DIRECTORIES: &[&str] = &[
    ".cargo",
    "crates/ripr",
    "crates/ripr-contract",
    "xtask",
    "tools/repo-policy",
];

/// What staging did, for the rehearsal log.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StageReport {
    pub(crate) commit: String,
    pub(crate) stripped_files: usize,
    pub(crate) stripped_modules: usize,
    pub(crate) stripped_bytes: usize,
    /// Fingerprint of the exact transformed path/content set, so a later check
    /// can tell this stage from one whose stripped file was restored.
    pub(crate) strip_digest: String,
}

impl StageReport {
    /// The strip identity a later verification must reproduce.
    pub(crate) fn identity(&self) -> StripIdentity {
        StripIdentity {
            files: self.stripped_files,
            modules: self.stripped_modules,
            bytes: self.stripped_bytes,
            digest: self.strip_digest.clone(),
        }
    }
}

/// The strip identity of a stage: how many files were stripped, how much was
/// removed, and a digest over the exact `path -> stripped content` set.
///
/// A count alone is not enough. `verify_stage` walks `git status`, so a
/// stripped file restored byte-for-byte to its `HEAD` content stops being
/// reported as modified and silently leaves the walk. The digest keeps the
/// restored path in the expected set, so the stage is refused instead of
/// accepted with its inline test modules back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StripIdentity {
    pub(crate) files: usize,
    pub(crate) modules: usize,
    pub(crate) bytes: usize,
    pub(crate) digest: String,
}

/// Cargo 1.95 can omit the dirty bit for a verbatim --manifest-path.
/// Use the ordinary spelling only for the short ASCII drive case verified
/// on Windows, when it resolves back to the exact retained manifest.
#[cfg(windows)]
pub(crate) fn ordinary_staged_manifest(manifest: &Path) -> Option<&Path> {
    use std::os::windows::fs::MetadataExt;

    let text = manifest.to_str()?;
    if !text.is_ascii() || !text.starts_with(r"\\?\") {
        return None;
    }
    let ordinary = Path::new(clone_path::argument(manifest).ok()?);
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    for part in manifest.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = fs::symlink_metadata(part).ok()?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (part == manifest && !metadata.is_file())
        {
            return None;
        }
    }
    let resolved = fs::canonicalize(ordinary).ok()?;
    (resolved.as_os_str() == manifest.as_os_str()).then_some(ordinary)
}

/// Check out `HEAD` of `workspace` into `stage` (which must not exist) as a
/// sparse local clone, then strip inline test modules from the staged
/// `crates/ripr/src` and write the marker. Only committed content is staged:
/// an uncommitted edit in the checkout is not packaged.
pub(crate) fn stage_workspace(workspace: &Path, stage: &Path) -> Result<StageReport, String> {
    prepare_workspace(workspace, stage, false)
}

/// A rehearsal may retain the committed checkout itself when the archive
/// producer would find no inline test module to strip.
pub(crate) fn stage_rehearsal_workspace(
    workspace: &Path,
    stage: &Path,
) -> Result<StageReport, String> {
    prepare_workspace(workspace, stage, true)
}

fn prepare_workspace(
    workspace: &Path,
    stage: &Path,
    allow_clean: bool,
) -> Result<StageReport, String> {
    if stage.exists() {
        return Err(format!(
            "publish stage {} already exists; refusing to stage over it",
            stage.display()
        ));
    }
    let commit = git_output(workspace, &["rev-parse", "--verify", "HEAD"])?;
    let workspace_arg = clone_path::argument(workspace)?;
    let stage_arg = clone_path::argument(stage)?;
    let parent = stage
        .parent()
        .ok_or_else(|| format!("publish stage {} has no parent", stage.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    git_output(
        parent,
        &[
            "clone",
            "--quiet",
            // Stage the committed bytes on every host: a global
            // `core.autocrlf=true` would otherwise rewrite the checkout to
            // CRLF and `verify_stage` compares against `git show` (LF).
            // `core.eol=lf` covers `text=auto` attributes, which otherwise
            // check out with the native (CRLF) ending on Windows.
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.eol=lf",
            "--shared",
            "--no-checkout",
            workspace_arg,
            stage_arg,
        ],
    )?;
    // Git 2.34 treats `--cone` on `sparse-checkout set` as a path.
    // Select cone mode for the command so the stage includes root files.
    let mut sparse = vec![
        "-c",
        "core.sparseCheckoutCone=true",
        "sparse-checkout",
        "set",
    ];
    sparse.extend_from_slice(STAGED_DIRECTORIES);
    git_output(stage, &sparse)?;
    git_output(stage, &["checkout", "--quiet", "--detach", commit.as_str()])?;

    let mut report = StageReport {
        commit: commit.clone(),
        ..StageReport::default()
    };
    strip_tree(stage, &stage.join(STRIPPED_SOURCE_ROOT), &mut report)?;
    if report.stripped_files == 0 {
        if allow_clean {
            report.strip_digest = clean_digest(&commit);
            verify_rehearsal_stage(stage, &commit, &report.identity())?;
            return Ok(report);
        }
        // The strict transform API requires something to strip; staging none
        // means the strip did not run on it, not that there was nothing to do.
        return Err(format!(
            "the publish transform changed no file under {STRIPPED_SOURCE_ROOT}; the stage would package the checkout as it is"
        ));
    }
    let marker = stage.join("crates/ripr").join(PUBLISH_STAGE_MARKER);
    fs::write(&marker, format!("{commit}\n"))
        .map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    let verified = verify_stage(stage)?;
    if verified.files != report.stripped_files
        || verified.modules != report.stripped_modules
        || verified.bytes != report.stripped_bytes
    {
        return Err(format!(
            "publish stage verification saw {} stripped files / {} modules / {} bytes, the strip wrote {} / {} / {}",
            verified.files,
            verified.modules,
            verified.bytes,
            report.stripped_files,
            report.stripped_modules,
            report.stripped_bytes
        ));
    }
    report.strip_digest = verified.digest;
    Ok(report)
}

fn strip_tree(stage: &Path, dir: &Path, report: &mut StageReport) -> Result<(), String> {
    let mut entries = fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    entries.sort_by_key(fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if kind.is_dir() {
            strip_tree(stage, &path, report)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            let text = fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let relative = path.strip_prefix(stage).unwrap_or(&path);
            let stripped =
                publish_transform(&text).map_err(|e| format!("{}: {e}", relative.display()))?;
            if stripped.changed() {
                fs::write(&path, &stripped.text)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                report.stripped_files += 1;
                report.stripped_modules += stripped.modules;
                report.stripped_bytes += text.len().saturating_sub(stripped.text.len());
            }
        }
    }
    Ok(())
}

/// Run `git` with fixed arguments in `dir` and return its trimmed stdout.
fn git_output(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_raw(dir, args).map(|text| text.trim().to_string())
}

/// Run `git` with fixed arguments in `dir` and return its stdout unchanged.
fn git_raw(dir: &Path, args: &[&str]) -> Result<String, String> {
    String::from_utf8(git_bytes(dir, args)?)
        .map_err(|e| format!("git {} printed non-UTF-8 output: {e}", args.join(" ")))
}

/// Keep Git path records as bytes until their membership in the sparse cone is known.
/// An inherited `GIT_DIR`-style variable (set by a hook or wrapper) would
/// point every command here at the caller's repository instead of `dir`, and
/// the sparse checkout would then rewrite the real checkout, so they are
/// cleared.
fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .map_err(|e| format!("git {} failed to start: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

/// Prove that `stage` is its `HEAD` with only the publish-stage edits: every
/// change Git reports is either the marker (untracked, holding `HEAD`) or a
/// modified `.rs` file under `crates/ripr/src` whose content is exactly the
/// strip of that file at `HEAD`. Anything else (a hand edit, a rewritten
/// lockfile, a stray file) is an error, because the marker would otherwise
/// identify such a package as a clean build of the commit.
///
/// Returns the strip identity of what it saw. Because the walk only visits
/// paths Git reports as changed, a stripped file restored to its `HEAD`
/// content disappears from it; callers that know the expected set must use
/// [`verify_stage_matches`] rather than trusting the count alone.
pub(crate) fn verify_stage(stage: &Path) -> Result<StripIdentity, String> {
    let head = git_output(stage, &["rev-parse", "--verify", "HEAD"])?;
    let status = git_raw(
        stage,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    let marker_path = format!("crates/ripr/{PUBLISH_STAGE_MARKER}");
    let mut marker_seen = false;
    let mut identity = StripIdentity::default();
    let mut stripped: Vec<(String, String)> = Vec::new();
    for entry in status.split('\0').filter(|entry| !entry.is_empty()) {
        let (code, path) = entry
            .split_at_checked(3)
            .ok_or_else(|| format!("publish stage has an unreadable status entry `{entry}`"))?;
        match code {
            "?? " if path == marker_path => {
                let text = fs::read_to_string(stage.join(path))
                    .map_err(|e| format!("cannot read {path}: {e}"))?;
                if text != format!("{head}\n") {
                    return Err(format!("publish-stage marker does not name HEAD {head}"));
                }
                marker_seen = true;
            }
            " M " if path.starts_with(STRIPPED_SOURCE_ROOT) && path.ends_with(".rs") => {
                let original = git_raw(stage, &["show", &format!("HEAD:{path}")])?;
                let expected = publish_transform(&original).map_err(|e| format!("{path}: {e}"))?;
                let actual = fs::read_to_string(stage.join(path))
                    .map_err(|e| format!("cannot read {path}: {e}"))?;
                if !expected.changed() || expected.text != actual {
                    return Err(format!(
                        "publish stage file {path} is not its HEAD content with inline test modules stripped, unpublished comments blanked and indentation dropped"
                    ));
                }
                identity.files += 1;
                identity.modules += expected.modules;
                identity.bytes += original.len().saturating_sub(actual.len());
                stripped.push((path.to_string(), sha256_hex(actual.as_bytes())));
            }
            _ => {
                return Err(format!(
                    "publish stage differs from HEAD beyond the strip: `{}` {path}",
                    code.trim_end()
                ));
            }
        }
    }
    if !marker_seen {
        return Err("publish stage has no marker".to_string());
    }
    stripped.sort();
    let mut listing = String::new();
    for (path, digest) in &stripped {
        listing.push_str(path);
        listing.push('\0');
        listing.push_str(digest);
        listing.push('\n');
    }
    identity.digest = sha256_hex(listing.as_bytes());
    Ok(identity)
}

/// Prove that `stage` is the same strip the rehearsal recorded, not merely a
/// self-consistent one. A stage whose stripped file was restored to `HEAD`
/// passes [`verify_stage`] with a smaller count; this refuses it, and also
/// refuses a swap that keeps the count but changes which files were stripped.
pub(crate) fn verify_stage_matches(stage: &Path, expected: &StripIdentity) -> Result<(), String> {
    let actual = verify_stage(stage)?;
    if actual.files != expected.files {
        return Err(format!(
            "publish stage strips {} file(s) but the rehearsal stripped {}; a stripped file was restored to its HEAD content",
            actual.files, expected.files
        ));
    }
    if actual.digest != expected.digest {
        return Err(format!(
            "publish stage strip digest {} does not match the rehearsal's {}; the stripped path/content set changed",
            actual.digest, expected.digest
        ));
    }
    if actual.modules != expected.modules || actual.bytes != expected.bytes {
        return Err(format!(
            "publish stage strip is {} modules / {} bytes, the rehearsal recorded {} / {}",
            actual.modules, actual.bytes, expected.modules, expected.bytes
        ));
    }
    Ok(())
}

/// Domain-separate the clean receipt from every digest of transformed files.
fn clean_digest(commit: &str) -> String {
    sha256_hex(format!("ripr-clean-source-v1\0{commit}").as_bytes())
}

/// Revalidate the retained source, not the caller's working tree. A legacy
/// transformed receipt can only pass the original exact-strip verifier.
pub(crate) fn verify_rehearsal_stage(
    stage: &Path,
    expected_commit: &str,
    expected: &StripIdentity,
) -> Result<(), String> {
    if !git_raw(stage, &["rev-parse", "--show-prefix"])?
        .trim_end_matches(['\r', '\n'])
        .is_empty()
        || git_output(stage, &["rev-parse", "--verify", "HEAD"])? != expected_commit
    {
        return Err("retained rehearsal root or commit does not match the receipt".into());
    }
    if expected.files != 0 {
        return verify_stage_matches(stage, expected);
    }
    if expected.modules != 0
        || expected.bytes != 0
        || expected.digest != clean_digest(expected_commit)
    {
        return Err("invalid clean rehearsal identity".into());
    }
    let marker = stage.join("crates/ripr").join(PUBLISH_STAGE_MARKER);
    match fs::symlink_metadata(&marker) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        _ => return Err("clean rehearsal source must not have a publish-stage marker".into()),
    }
    let paths = clean_inputs::verify(stage, expected_commit)?;
    if !git_raw(
        stage,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
        ],
    )?
    .is_empty()
    {
        return Err("retained clean rehearsal checkout has changed".into());
    }
    if paths.is_empty() {
        return Err("clean rehearsal has no committed ripr Rust source".into());
    }
    for path in paths {
        let actual = fs::read_to_string(stage.join(&path))
            .map_err(|e| format!("cannot read committed {path}: {e}"))?;
        let stripped = publish_transform(&actual).map_err(|e| format!("{path}: {e}"))?;
        if stripped.changed() {
            return Err(format!(
                "retained clean rehearsal source has inline tests or unpublished comments: {path}"
            ));
        }
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// One source file after the strip.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stripped {
    pub(crate) text: String,
    pub(crate) modules: usize,
    /// Comments blanked by [`publish_transform`]; always zero from
    /// [`strip_inline_test_modules`] alone.
    pub(crate) comments: usize,
    /// Lines whose leading indentation [`publish_transform`] dropped
    /// (`publish_stage/indentation.rs`, #14198).
    pub(crate) indented_lines: usize,
}

impl Stripped {
    /// Whether the transform changed the file at all.
    pub(crate) fn changed(&self) -> bool {
        self.modules > 0 || self.comments > 0 || self.indented_lines > 0
    }
}

/// The whole publish-stage edit of one `crates/ripr/src` file: inline
/// `#[cfg(test)]` modules removed ([`strip_inline_test_modules`]), then the
/// comments no reader of the published crate can see blanked
/// (`publish_stage/comments.rs`, #20334). Every caller that stages, verifies
/// or inventories a staged file uses this one function, so they cannot
/// disagree about what a staged file is.
pub(crate) fn publish_transform(source: &str) -> Result<Stripped, String> {
    let stripped = strip_inline_test_modules(source)?;
    let (text, comments) = comments::blank_unpublished_comments(&stripped.text)?;
    let (text, indented_lines) = indentation::drop_indentation(&text)?;
    Ok(Stripped {
        text,
        modules: stripped.modules,
        comments,
        indented_lines,
    })
}

/// Remove every inline module (`mod name { .. }`) carrying the attribute
/// `#[cfg(test)]`, together with its other attributes, its doc comments and
/// the line break after it. Out-of-line declarations (`mod name;`) are kept:
/// their files are left out by the package `include` list instead. A module
/// nested in a stripped module goes with it. Source that does not parse, before
/// or after the edit, is an error rather than a guess.
pub(crate) fn strip_inline_test_modules(source: &str) -> Result<Stripped, String> {
    let parsed = SourceFile::parse(source, Edition::Edition2024);
    if let Some(error) = parsed.errors().first() {
        return Err(format!("does not parse, so it is not stripped: {error}"));
    }
    let mut ranges: Vec<TextRange> = Vec::new();
    for module in parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
    {
        if module.item_list().is_none() || !is_cfg_test(&module) {
            continue;
        }
        let range = module.syntax().text_range();
        // Descendants come in source order, so an enclosing module was seen first.
        if ranges
            .last()
            .is_some_and(|outer| outer.contains_range(range))
        {
            continue;
        }
        ranges.push(range);
    }
    let modules = ranges.len();
    let mut text = source.to_string();
    for range in ranges.iter().rev() {
        let start = usize::from(range.start());
        let end = line_break_end(source, usize::from(range.end()));
        text.replace_range(start..end, "");
    }
    if modules > 0 {
        let reparsed = SourceFile::parse(&text, Edition::Edition2024);
        if let Some(error) = reparsed.errors().first() {
            return Err(format!(
                "no longer parses after its inline test modules were stripped: {error}"
            ));
        }
        let left = reparsed
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Module::cast)
            .any(|module| module.item_list().is_some() && is_cfg_test(&module));
        if left {
            return Err("still holds an inline #[cfg(test)] module after the strip".to_string());
        }
    }
    Ok(Stripped {
        text,
        modules,
        comments: 0,
        indented_lines: 0,
    })
}

fn is_cfg_test(module: &ast::Module) -> bool {
    module.attrs().any(|attr| {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        text == "#[cfg(test)]"
    })
}

/// `end` moved past one `\n` or `\r\n` that directly follows it.
fn line_break_end(source: &str, end: usize) -> usize {
    let rest = &source[end..];
    if rest.starts_with("\r\n") {
        end + 2
    } else if rest.starts_with('\n') {
        end + 1
    } else {
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary repository with `files` committed, plus `untracked`.
    fn committed_workspace(
        root: &Path,
        files: &[(&str, &str)],
        untracked: &[(&str, &str)],
    ) -> Result<std::path::PathBuf, String> {
        let io = |e: std::io::Error| e.to_string();
        let _ = fs::remove_dir_all(root);
        let workspace = root.join("workspace");
        // Pin checkout bytes to the committed bytes. The host's global
        // `core.autocrlf` would otherwise rewrite this fixture to CRLF, and
        // the strip comparison would fail for a reason the product never
        // sees: the real repository pins `eol=lf` in `.gitattributes`.
        fs::create_dir_all(&workspace).map_err(io)?;
        fs::write(workspace.join(".gitattributes"), "* -text\n").map_err(io)?;
        for (path, body) in files.iter().chain(untracked) {
            let file = workspace.join(path);
            fs::create_dir_all(file.parent().ok_or("no parent")?).map_err(io)?;
            fs::write(&file, body).map_err(io)?;
        }
        git_output(&workspace, &["init", "-q"])?;
        git_output(&workspace, &["config", "core.autocrlf", "false"])?;
        git_output(&workspace, &["add", "--", ".gitattributes"])?;
        for (path, _) in files {
            git_output(&workspace, &["add", "--", path])?;
        }
        git_output(
            &workspace,
            &[
                "-c",
                "user.name=stage-test",
                "-c",
                "user.email=stage-test@example.invalid",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
        )?;
        Ok(workspace)
    }

    #[test]
    fn strips_an_inline_test_module_with_its_attributes_and_docs() -> Result<(), String> {
        let source = "pub fn keep() -> u8 {\n    1\n}\n\n/// Unit tests.\n#[cfg(test)]\n#[doc(hidden)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn one() {\n        assert_eq!(keep(), 1);\n    }\n}\n";
        let stripped = strip_inline_test_modules(source)?;
        assert_eq!(stripped.modules, 1);
        assert_eq!(stripped.text, "pub fn keep() -> u8 {\n    1\n}\n\n");
        Ok(())
    }

    #[test]
    fn a_brace_line_inside_a_test_raw_string_does_not_end_the_module() -> Result<(), String> {
        // A line-based strip stops at the first column-0 `}` and leaves the
        // rest of the raw string behind; the parser does not.
        let source = "pub fn keep() {}\n\n#[cfg(test)]\nmod tests {\n    const FIXTURE: &str = r#\"\nfn fixture() {\n}\nmod inner {\n\"#;\n}\n\npub fn after() {}\n";
        let stripped = strip_inline_test_modules(source)?;
        assert_eq!(stripped.modules, 1);
        assert_eq!(stripped.text, "pub fn keep() {}\n\n\npub fn after() {}\n");
        Ok(())
    }

    #[test]
    fn keeps_out_of_line_declarations_and_other_cfgs() -> Result<(), String> {
        let source = "#[cfg(test)]\nmod tests;\n\n#[cfg(any(test, feature = \"x\"))]\nmod shared {\n    pub fn helper() {}\n}\n\n#[cfg(not(test))]\nmod live {}\n\n#[cfg(feature = \"test\")]\nmod featured {}\n";
        let stripped = strip_inline_test_modules(source)?;
        assert_eq!(stripped.modules, 0);
        assert_eq!(stripped.text, source);
        Ok(())
    }

    #[test]
    fn strips_a_nested_test_module_once_and_keeps_its_production_parent() -> Result<(), String> {
        let source = "mod outer {\n    pub fn live() {}\n\n    #[cfg( test )]\n    mod tests {\n        #[cfg(test)]\n        mod deeper {}\n    }\n}\n";
        let stripped = strip_inline_test_modules(source)?;
        assert_eq!(stripped.modules, 1);
        assert_eq!(
            stripped.text,
            "mod outer {\n    pub fn live() {}\n\n    }\n"
        );
        Ok(())
    }

    #[test]
    fn source_that_does_not_parse_is_refused() {
        let refused = strip_inline_test_modules("#[cfg(test)]\nmod tests {\n");
        assert!(matches!(refused, Err(e) if e.contains("does not parse")));
    }

    #[test]
    fn stages_head_of_the_members_strips_only_ripr_source_and_marks_the_commit()
    -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        let root = std::env::temp_dir().join(format!("ripr-stage-test-{}", std::process::id()));
        let test_module =
            "pub fn live() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n";
        let workspace = committed_workspace(
            &root,
            &[
                ("Cargo.toml", "[workspace]\n"),
                ("crates/ripr/src/lib.rs", test_module),
                ("crates/ripr/src/nested/deep.rs", test_module),
                ("crates/ripr-contract/src/lib.rs", test_module),
                ("docs/guide.md", "not staged\n"),
            ],
            &[("crates/ripr/src/scratch.rs", "untracked\n")],
        )?;
        // An uncommitted edit is not staged: the stage is HEAD.
        fs::write(workspace.join("Cargo.toml"), "edited\n").map_err(io)?;
        let head = git_output(&workspace, &["rev-parse", "HEAD"])?;

        let stage = root.join("stage");
        let report = stage_workspace(&workspace, &stage)?;
        assert_eq!(
            (
                report.commit.as_str(),
                report.stripped_files,
                report.stripped_modules
            ),
            (head.as_str(), 2, 2)
        );
        assert_eq!(git_output(&stage, &["rev-parse", "HEAD"])?, head);
        assert_eq!(
            fs::read_to_string(stage.join("Cargo.toml")).map_err(io)?,
            "[workspace]\n"
        );
        for stripped in ["crates/ripr/src/lib.rs", "crates/ripr/src/nested/deep.rs"] {
            assert_eq!(
                fs::read_to_string(stage.join(stripped)).map_err(io)?,
                "pub fn live() {}\n\n"
            );
        }
        // Only ripr is stripped; the contract crate keeps its tests.
        assert_eq!(
            fs::read_to_string(stage.join("crates/ripr-contract/src/lib.rs")).map_err(io)?,
            test_module
        );
        assert!(!stage.join("docs/guide.md").exists());
        assert!(!stage.join("crates/ripr/src/scratch.rs").exists());
        assert_eq!(
            fs::read_to_string(stage.join("crates/ripr").join(PUBLISH_STAGE_MARKER)).map_err(io)?,
            format!("{head}\n")
        );
        assert_eq!(verify_stage(&stage)?.files, 2);
        // Any other difference from HEAD fails verification: a hand edit of a
        // stripped file, an edit outside the stripped source, a stray file.
        let lib = stage.join("crates/ripr/src/lib.rs");
        fs::write(&lib, "pub fn live() {}\npub fn extra() {}\n").map_err(io)?;
        assert!(matches!(verify_stage(&stage), Err(e) if e.contains("is not its HEAD content")));
        fs::write(&lib, "pub fn live() {}\n\n").map_err(io)?;
        assert_eq!(verify_stage(&stage)?.files, 2);
        fs::write(stage.join("Cargo.toml"), "[workspace]\nmembers = []\n").map_err(io)?;
        assert!(matches!(verify_stage(&stage), Err(e) if e.contains("beyond the strip")));
        fs::write(stage.join("Cargo.toml"), "[workspace]\n").map_err(io)?;
        fs::write(stage.join("crates/ripr/src/stray.rs"), "pub fn s() {}\n").map_err(io)?;
        assert!(matches!(verify_stage(&stage), Err(e) if e.contains("beyond the strip")));
        fs::remove_file(stage.join("crates/ripr/src/stray.rs")).map_err(io)?;
        let marker = stage.join("crates/ripr").join(PUBLISH_STAGE_MARKER);
        fs::write(&marker, "0000000000000000000000000000000000000000\n").map_err(io)?;
        assert!(matches!(verify_stage(&stage), Err(e) if e.contains("does not name HEAD")));
        fs::remove_file(&marker).map_err(io)?;
        assert!(matches!(verify_stage(&stage), Err(e) if e.contains("no marker")));
        // An existing stage is never staged over.
        assert!(
            matches!(stage_workspace(&workspace, &stage), Err(e) if e.contains("already exists"))
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_stripped_file_restored_to_head_is_refused_against_the_recorded_strip() -> Result<(), String>
    {
        let io = |e: std::io::Error| e.to_string();
        let root = std::env::temp_dir().join(format!("ripr-stage-restore-{}", std::process::id()));
        let test_module =
            "pub fn live() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n";
        let workspace = committed_workspace(
            &root,
            &[
                ("Cargo.toml", "[workspace]\n"),
                ("crates/ripr/src/lib.rs", test_module),
                ("crates/ripr/src/nested/deep.rs", test_module),
            ],
            &[],
        )?;
        let stage = root.join("stage");
        let report = stage_workspace(&workspace, &stage)?;
        assert_eq!(report.stripped_files, 2);
        verify_stage_matches(&stage, &report.identity())?;

        // A stage with the right counts but a different stripped set is
        // refused by the digest, not only by the count.
        let mut wrong_set = report.identity();
        wrong_set.digest = "0".repeat(64);
        let swapped = verify_stage_matches(&stage, &wrong_set);
        assert!(
            matches!(swapped, Err(ref e) if e.contains("strip digest")),
            "a different stripped path/content set must be refused: {swapped:?}"
        );

        // Restore one stripped file byte-for-byte to its HEAD content. Git no
        // longer reports it as modified, so the status walk drops it and the
        // self-consistent check still passes with a smaller count.
        let restored = stage.join("crates/ripr/src/nested/deep.rs");
        fs::write(&restored, test_module).map_err(io)?;
        assert_eq!(
            verify_stage(&stage)?.files,
            1,
            "the restored path leaves the status walk, which is why a count alone cannot catch it"
        );
        let refused = verify_stage_matches(&stage, &report.identity());
        assert!(
            matches!(refused, Err(ref e) if e.contains("restored to its HEAD content")),
            "a restored stripped file must be refused against the recorded strip: {refused:?}"
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn clean_rehearsal_is_bound_to_an_unchanged_marker_free_commit() -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        let root =
            std::env::temp_dir().join(format!("ripr-rehearsal-clean-{}", std::process::id()));
        let lib = "#[cfg(test)]\nmod tests;\n";
        let companion = "pub const VERSION: u8 = 3;\n";
        let workspace = committed_workspace(
            &root,
            &[
                ("crates/ripr/src/lib.rs", lib),
                ("crates/ripr/src/tests.rs", "#[test] fn works() {}\n"),
                ("crates/ripr-contract/src/lib.rs", companion),
            ],
            &[],
        )?;
        let stage = root.join("stage");
        let report = stage_rehearsal_workspace(&workspace, &stage)?;
        let id = report.identity();
        assert_eq!(
            report.commit,
            git_output(&workspace, &["rev-parse", "HEAD"])?
        );
        assert_eq!((id.files, id.modules, id.bytes), (0, 0, 0));
        assert_eq!(
            fs::read(stage.join("crates/ripr-contract/src/lib.rs")).map_err(io)?,
            companion.as_bytes()
        );
        let verify = || verify_rehearsal_stage(&stage, &report.commit, &id);
        verify()?;
        assert!(verify_rehearsal_stage(&stage, &"0".repeat(40), &id).is_err());
        let mut wrong = id.clone();
        wrong.digest = "0".repeat(64);
        assert!(verify_rehearsal_stage(&stage, &report.commit, &wrong).is_err());
        assert!(verify_rehearsal_stage(&stage.join("crates/ripr"), &report.commit, &id).is_err());
        for path in [
            stage.join("crates/ripr").join(PUBLISH_STAGE_MARKER),
            stage.join("crates/ripr/src/untracked.rs"),
        ] {
            assert!(!path.exists());
            fs::write(&path, &report.commit).map_err(io)?;
            assert!(verify().is_err(), "accepted {}", path.display());
            fs::remove_file(path).map_err(io)?;
            verify()?;
        }
        let path = stage.join("crates/ripr/src/lib.rs");
        fs::write(&path, "pub fn changed() {}\n").map_err(io)?;
        assert!(verify().is_err());
        fs::write(path, lib).map_err(io)?;
        verify()?;
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn clean_rehearsal_compares_the_selected_package_inputs() -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        let root = std::env::temp_dir().join(format!("ripr-clean-cone-{}", std::process::id()));
        println!("full-cone fixture: {}", root.display());
        let inputs = [
            "Cargo.lock",
            "crates/notice",
            "tools/notice",
            "tools/repo-policy/data/list",
            "crates/ripr/build.rs",
            "crates/ripr-contract/examples/input.dat",
        ];
        let mut files = vec![
            ("crates/ripr/src/lib.rs", "pub fn live() {}\n"),
            ("tools/outside/omitted", "outside\n"),
        ];
        files.extend(inputs.iter().map(|name| (*name, "original\n")));
        let workspace = committed_workspace(&root, &files, &[])?;
        let stage = root.join("stage");
        let report = stage_rehearsal_workspace(&workspace, &stage)?;
        let verify = || verify_rehearsal_stage(&stage, &report.commit, &report.identity());
        assert!(!stage.join("tools/outside").exists());
        for name in inputs {
            let file = stage.join(name);
            fs::write(&file, "modified\n").map_err(io)?;
            let err = verify().err().ok_or("expected a refusal")?;
            assert!(
                err.contains("bytes differ from Git") && err.contains(name),
                "{err}"
            );
            fs::write(&file, "original\n").map_err(io)?;
        }
        let lost = stage.join("Cargo.lock");
        fs::remove_file(&lost).map_err(io)?;
        assert!(
            verify()
                .err()
                .ok_or("expected a refusal")?
                .contains("missing clean stage input: Cargo.lock")
        );
        fs::write(lost, "original\n").map_err(io)?;
        let extra = stage.join("crates/ripr/extra.dat");
        fs::write(&extra, "extra").map_err(io)?;
        assert!(
            verify()
                .err()
                .ok_or("expected a refusal")?
                .contains("unexpected clean stage input")
        );
        fs::remove_file(extra).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let path = stage.join("crates/notice");
            let old_mode = fs::symlink_metadata(&path).map_err(io)?.permissions();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).map_err(io)?;
            assert!(
                verify()
                    .err()
                    .ok_or("expected a refusal")?
                    .contains("executable mode differs")
            );
            fs::set_permissions(&path, old_mode).map_err(io)?;
            fs::remove_file(&path).map_err(io)?;
            symlink("../Cargo.lock", &path).map_err(io)?;
            assert!(
                verify()
                    .err()
                    .ok_or("expected a refusal")?
                    .contains("not a regular file")
            );
            fs::remove_file(&path).map_err(io)?;
            fs::write(path, "original\n").map_err(io)?;
        }
        verify()?;
        fs::remove_dir_all(root).map_err(io)
    }

    #[cfg(unix)]
    #[test]
    fn clean_rehearsal_checks_committed_modes_and_refuses_tracked_links() -> Result<(), String> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let io = |e: std::io::Error| e.to_string();
        let root = std::env::temp_dir().join(format!("ripr-clean-modes-{}", std::process::id()));
        println!("tracked mode fixture: {}", root.display());
        let work = committed_workspace(
            &root,
            &[
                ("crates/ripr/src/lib.rs", "pub fn live() {}\n"),
                ("tools/helper", "fixture\n"),
            ],
            &[],
        )?;
        let commit = || {
            git_output(
                &work,
                &[
                    "-c",
                    "user.name=stage-test",
                    "-c",
                    "user.email=stage-test@example.invalid",
                    "commit",
                    "-qm",
                    "fixture mode",
                ],
            )
        };
        git_output(&work, &["update-index", "--chmod=+x", "tools/helper"])?;
        commit()?;
        let stage = root.join("stage");
        let report = stage_rehearsal_workspace(&work, &stage)?;
        fs::set_permissions(
            stage.join("tools/helper"),
            fs::Permissions::from_mode(0o644),
        )
        .map_err(io)?;
        let err = verify_rehearsal_stage(&stage, &report.commit, &report.identity())
            .err()
            .ok_or("expected a refusal")?;
        assert!(err.contains("executable mode differs"), "{err}");
        symlink("helper", work.join("tools/link")).map_err(io)?;
        git_output(&work, &["add", "--", "tools/link"])?;
        commit()?;
        let err = stage_rehearsal_workspace(&work, &root.join("link-stage"))
            .err()
            .ok_or("expected a refusal")?;
        assert!(
            err.contains("unsupported tracked input") && err.contains("tools/link"),
            "{err}"
        );
        fs::remove_dir_all(root).map_err(io)
    }

    #[cfg(unix)]
    #[test]
    fn clean_rehearsal_decodes_only_selected_git_names() -> Result<(), String> {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let root = std::env::temp_dir().join(format!("ripr-cone-name-{}", std::process::id()));
        println!("filename fixture: {}", root.display());
        let work = committed_workspace(
            &root,
            &[("crates/ripr/src/lib.rs", "pub fn live() {}\n")],
            &[],
        )?;
        let name = OsStr::from_bytes(b"caf\xe9.txt");
        let commit_file = |dir: &str| -> Result<(), String> {
            let directory = work.join(dir);
            fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
            fs::write(directory.join(name), b"fixture\n").map_err(|e| e.to_string())?;
            git_output(&work, &["add", "--force", "--", dir])?;
            git_output(
                &work,
                &[
                    "-c",
                    "user.name=fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "commit",
                    "-qm",
                    "filename fixture",
                ],
            )?;
            Ok(())
        };
        commit_file("docs")?;
        commit_file("crates/ripr-extra")?;
        let stage = root.join("excluded");
        let staged = stage_rehearsal_workspace(&work, &stage);
        for omitted in ["docs", "crates/ripr-extra"] {
            assert!(!stage.join(omitted).join(name).exists());
        }
        let report = staged?;
        assert_eq!(report.stripped_files, 0);
        verify_rehearsal_stage(&stage, &report.commit, &report.identity())?;

        // Direct files of the ancestor crates/ are selected, including this same basename.
        commit_file("crates")?;
        let stage = root.join("selected");
        let error = stage_rehearsal_workspace(&work, &stage)
            .err()
            .ok_or("expected a refusal")?;
        assert!(stage.join("crates").join(name).is_file());
        assert_eq!(error, r"selected Git path is not UTF-8: crates/caf\xe9.txt");
        fs::remove_dir_all(root).map_err(|e| e.to_string())
    }

    #[test]
    fn clean_rehearsal_refuses_checkout_conversion_of_selected_data() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("ripr-clean-eol-{}", std::process::id()));
        println!("checkout conversion fixture: {}", root.display());
        let work = committed_workspace(
            &root,
            &[
                ("crates/ripr/src/lib.rs", "pub fn live() {}\n"),
                ("crates/ripr/.gitattributes", "*.dat text eol=crlf\n"),
                ("crates/ripr/data.dat", "one\ntwo\n"),
            ],
            &[],
        )?;
        let stage = root.join("stage");
        let err = stage_rehearsal_workspace(&work, &stage)
            .err()
            .ok_or("expected a refusal")?;
        assert_eq!(
            fs::read(stage.join("crates/ripr/data.dat")).map_err(|e| e.to_string())?,
            b"one\r\ntwo\r\n"
        );
        assert!(
            err.contains("size differs from Git") && err.contains("data.dat"),
            "{err}"
        );
        fs::remove_dir_all(root).map_err(|e| e.to_string())
    }

    #[test]
    fn a_stage_that_strips_nothing_is_refused() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("ripr-stage-empty-{}", std::process::id()));
        let workspace = committed_workspace(
            &root,
            &[("crates/ripr/src/lib.rs", "pub fn live() {}\n")],
            &[],
        )?;
        let refused = stage_workspace(&workspace, &root.join("stage"));
        assert!(matches!(refused, Err(e) if e.contains("the publish transform changed no file")));
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn a_file_changed_only_by_blanked_comments_is_staged_and_verified() -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        let root = std::env::temp_dir().join(format!("ripr-stage-comments-{}", std::process::id()));
        let commented = "//! Kept module docs.\n\n// A note no build reads.\n/// Private docs.\nfn hidden() {}\n\n/// Public docs.\npub fn shown() {\n    hidden(); // trailing\n}\n";
        let workspace = committed_workspace(
            &root,
            &[
                ("Cargo.toml", "[workspace]\n"),
                ("crates/ripr/src/lib.rs", commented),
                ("crates/ripr-contract/src/lib.rs", commented),
            ],
            &[],
        )?;
        let stage = root.join("stage");
        let report = stage_workspace(&workspace, &stage)?;
        assert_eq!((report.stripped_files, report.stripped_modules), (1, 0));
        let staged = fs::read_to_string(stage.join("crates/ripr/src/lib.rs")).map_err(io)?;
        assert_eq!(
            staged,
            "//! Kept module docs.\n\n\n\nfn hidden() {}\n\n/// Public docs.\npub fn shown() {\nhidden();\n}\n"
        );
        assert_eq!(report.stripped_bytes, commented.len() - staged.len());
        // Only ripr is transformed; the contract crate keeps its comments.
        assert_eq!(
            fs::read_to_string(stage.join("crates/ripr-contract/src/lib.rs")).map_err(io)?,
            commented
        );
        verify_stage_matches(&stage, &report.identity())?;
        // A comment put back by hand is not the transform of HEAD.
        fs::write(
            stage.join("crates/ripr/src/lib.rs"),
            staged.replace("hidden();", "hidden(); // back"),
        )
        .map_err(io)?;
        let refused = verify_stage(&stage);
        assert!(
            matches!(&refused, Err(e) if e.contains("unpublished comments blanked")),
            "{refused:?}"
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
