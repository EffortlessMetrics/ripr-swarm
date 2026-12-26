use std::path::{Component, Path, PathBuf};

#[cfg(test)]
pub(crate) use ripr_contract::path_identity::path_identity_key_with;

pub(crate) use ripr_contract::path_identity::{
    host_paths_case_insensitive, path_identity_key, path_identity_key_on,
};

/// Show an in-root human location from the invocation directory (#15473, #15566).
/// At the root or outside it, retain the shared finding spelling. A line break
/// in the name is spelled, so the location stays on its row (#17514).
pub(crate) fn human_location_text(root: &Path, file: &Path) -> String {
    prose_path_text(&human_location_spelling(root, file))
}

fn human_location_spelling(root: &Path, file: &Path) -> String {
    let shared = crate::analysis::finding_location_text(root, file);
    // A producer may supply an already-relative path outside the root prefix.
    // Its fallback can also start with "./", which is not a root marker here.
    if file.is_relative() && !file.starts_with(root) {
        return shared;
    }
    match invocation_depth_below(root) {
        Some(depth) => relative_to_invocation_dir(&shared, depth),
        None => shared,
    }
}

/// Pure core of [`human_location_text`]: `depth` is how many directories the
/// invocation directory sits below the root.
fn relative_to_invocation_dir(shared: &str, depth: usize) -> String {
    match shared.strip_prefix("./") {
        // Only undo the literal-percent escape. A name containing the text
        // `%0A` must stay on one line, and a non-UTF-8 byte keeps its escape.
        Some(rest) if depth > 0 => format!("{}{}", "../".repeat(depth), rest.replace("%25", "%")),
        _ => shared.to_string(),
    }
}

/// Components between the root and the process working directory, or `None`
/// unless the working directory is strictly below the resolved analysis root.
fn invocation_depth_below(root: &Path) -> Option<usize> {
    Some(invocation_dir_below(root)?.components().count())
}

/// The process working directory relative to the resolved analysis root, or
/// `None` unless it is strictly below that root.
fn invocation_dir_below(root: &Path) -> Option<PathBuf> {
    if root == Path::new(".") {
        return None;
    }
    let cwd = std::fs::canonicalize(std::env::current_dir().ok()?).ok()?;
    let root = std::fs::canonicalize(root).ok()?;
    let below = cwd.strip_prefix(root).ok()?;
    (below != Path::new("")).then(|| below.to_path_buf())
}

/// The directory a printed command must enter so that it runs from
/// `<root>/<run_dir>` when pasted where `ripr` ran, by the same rule as
/// [`human_location_text`] (#20823). `run_dir` is root-relative with `/`
/// separators, and `None` for the root itself. The result is `None` when the
/// invocation directory is already the right one.
pub(crate) fn human_run_dir(root: &Path, run_dir: Option<&str>) -> Option<String> {
    match invocation_dir_below(root) {
        Some(below) => run_dir_from(&below, run_dir.unwrap_or_default()),
        None => run_dir.map(ToString::to_string),
    }
}

/// Pure core of [`human_run_dir`]: `below` is the invocation directory
/// relative to the root.
fn run_dir_from(below: &Path, run_dir: &str) -> Option<String> {
    let mut from = below.components().peekable();
    let mut to = Path::new(run_dir).components().peekable();
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    let steps = from
        .map(|_| "..".to_string())
        .chain(to.map(|part| part.as_os_str().to_string_lossy().into_owned()))
        .collect::<Vec<_>>();
    (!steps.is_empty()).then(|| steps.join("/"))
}

/// Anchor an output or default-artifact path to a resolved command root
/// (#17768): an absolute path is kept, a relative one is root-relative (the
/// `check` / `rerun` contract). A root of `.` (or empty) keeps the typed
/// spelling so printed paths stay short.
pub(crate) fn anchor_under_root(root: &Path, out: &Path) -> std::path::PathBuf {
    if out.is_absolute() || root.as_os_str().is_empty() || root == Path::new(".") {
        out.to_path_buf()
    } else {
        root.join(out)
    }
}

/// Render a path with stable slash separators for JSON and Markdown output.
pub(crate) fn display_path(path: &Path) -> String {
    display_path_for_host(&crate::analysis::stable_path_text(path), cfg!(windows))
}

/// [`display_path`] with the separator rule taken from `windows` instead of
/// the host (see [`crate::analysis::stable_path_text_on`]).
fn display_path_on(path: &Path, windows: bool) -> String {
    display_path_for_host(
        &crate::analysis::stable_path_text_on(path, windows),
        windows,
    )
}

/// Render a related-test or other source-file path without collapsing a literal
/// Unix backslash into a directory separator (#7838).
pub(crate) fn display_source_path(path: &Path) -> String {
    display_path_for_host(
        &crate::analysis::stable_source_path_text(path),
        cfg!(windows),
    )
}

/// [`display_path`] with the host explicit. A canonical Windows root is
/// verbatim (`\\?\<drive>:\…`); slash-unifying it alone printed
/// `//?/<drive>:/…`, a spelling no shell or editor takes and one other surfaces
/// never printed (`artifact.repository.root` already read `<drive>:/…`). The reducible verbatim
/// forms fold to their plain spelling, as `human_path_text` does (#9660).
fn display_path_for_host(text: &str, windows: bool) -> String {
    fold_verbatim_for_host(display_path_text(text), windows)
}

/// Fold an already slash-unified Windows verbatim path to its plain spelling
/// on Windows; elsewhere the text is returned unchanged. Shared by every
/// slash-unifying path renderer so a producer and a consumer that rebuilds
/// the same root never disagree on `//?/` (#9660).
pub(crate) fn fold_verbatim_on_host(unified: String) -> String {
    fold_verbatim_for_host(unified, cfg!(windows))
}

fn fold_verbatim_for_host(unified: String, windows: bool) -> String {
    if windows && let Some(plain) = strip_windows_verbatim_prefix(&unified) {
        return plain;
    }
    unified
}

/// The part of a finding's file that CI consumers resolve from the checkout:
/// an absolute `--root` prefix is dropped, while a relative root keeps its
/// spelling (it already names a path under the invoking directory).
/// Renderers apply their own text encoding to the result.
pub(crate) fn repository_relative_path<'a>(root: &Path, file: &'a Path) -> &'a Path {
    if root.is_absolute() {
        file.strip_prefix(root).unwrap_or(file)
    } else {
        file
    }
}

/// Render [`repository_relative_path`] as stable text without a leading `./`,
/// so `--root .`, `--root ./` and `--root "$PWD"` render the same path.
pub(crate) fn repository_display_path(root: &Path, file: &Path) -> String {
    let mut displayed = display_path(repository_relative_path(root, file));
    while let Some(stripped) = displayed.strip_prefix("./") {
        displayed = stripped.to_string();
    }
    displayed
}

/// Where the analyzed root sits under its Git checkout's top level, for the
/// surfaces whose consumers resolve a finding's file from that top level
/// rather than from the invoking directory: GitHub workflow annotations
/// (`file=` resolves against `GITHUB_WORKSPACE`) and SARIF uploads (code
/// scanning resolves `artifactLocation.uri` against the repository root).
///
/// Without an anchor those surfaces print the file relative to `--root`
/// (absolute root) or as the invoking spelling (relative root), so a run
/// whose root is a workspace member below the top level (`--root
/// "$PWD/crates/app"`, or `--root .` from inside `crates/app`) annotated
/// `src/lib.rs`, a file that does not exist at the top level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CheckoutAnchor {
    /// The root's path below the top level (empty when the root is the top
    /// level). `None` when no Git top level was established, for example a
    /// `--diff` run outside any work tree: renderers then keep the
    /// root-relative spelling of [`repository_display_path`].
    root_prefix: Option<PathBuf>,
}

impl CheckoutAnchor {
    /// No established top level: renderers keep their root-relative spelling.
    pub(crate) fn unknown() -> Self {
        Self { root_prefix: None }
    }

    /// The root is `prefix` below the checkout top level (empty for the top
    /// level itself).
    pub(crate) fn below_top_level(prefix: PathBuf) -> Self {
        Self {
            root_prefix: Some(prefix),
        }
    }

    /// Ask Git where `root` sits under its work tree. Any failure (no work
    /// tree, no Git, a root outside the discovered top level, a root Git
    /// ignores or whose ignore status it cannot answer) yields
    /// [`CheckoutAnchor::unknown`], never an invented prefix.
    pub(crate) fn discover(root: &Path) -> Self {
        let Ok(canonical_root) = std::fs::canonicalize(root) else {
            return Self::unknown();
        };
        let Some(top_level) = crate::git::discovered_work_tree_toplevel(
            &canonical_root,
            std::time::Duration::from_secs(5),
        ) else {
            return Self::unknown();
        };
        let Ok(prefix) = canonical_root.strip_prefix(&top_level) else {
            return Self::unknown();
        };
        // A root Git ignores (a scratch fixture under `target/`, a vendored
        // tree) is not part of the checkout those consumers resolve against,
        // so prefixing it would name a file the checkout does not carry.
        // Only Git's negative answer admits the prefix.
        if !prefix.as_os_str().is_empty()
            && crate::git::work_tree_path_ignored(
                &top_level,
                prefix,
                std::time::Duration::from_secs(5),
            ) != Some(false)
        {
            return Self::unknown();
        }
        Self::below_top_level(prefix.to_path_buf())
    }

    /// `file` (a finding path) as a path relative to the checkout top level.
    ///
    /// Producers spell finding files two ways: Rust findings join the root
    /// (`crates/app/src/lib.rs` under `--root crates/app`, `./src/lib.rs`
    /// under `--root .`), while preview-language findings (Python,
    /// TypeScript, JavaScript) are already root-relative (`src/app.py`).
    /// A root-joined spelling strips the root; any other plain relative
    /// spelling is root-relative. When both readings are lexically possible
    /// (a root-relative file whose first directory repeats the root's
    /// spelling) the file system decides: only a file that exists under the
    /// root and not at the invoking-directory spelling is read
    /// root-relative.
    ///
    /// Falls back to [`repository_relative_path`] when no top level is
    /// known or neither reading is a plain path below the root (a `..`
    /// remainder never resolves upward).
    pub(crate) fn relative_path(&self, root: &Path, file: &Path) -> PathBuf {
        if self.root_prefix.is_none() {
            return repository_relative_path(root, file).to_path_buf();
        }
        let joined = file
            .strip_prefix(root)
            .ok()
            .filter(|below_root| is_plain_relative(below_root));
        let root_relative = (!file.has_root() && is_plain_relative(file)).then_some(file);
        let below_root = match (joined, root_relative) {
            (Some(joined), Some(root_relative)) => {
                if root.join(root_relative).exists() && !file.exists() {
                    root_relative
                } else {
                    joined
                }
            }
            (Some(joined), None) => joined,
            (None, Some(root_relative)) => root_relative,
            (None, None) => return repository_relative_path(root, file).to_path_buf(),
        };
        self.root_relative_path(below_root)
    }

    /// `relative` (a path already relative to the root, such as a repo
    /// seam's file) as a path relative to the checkout top level. Unchanged
    /// when no top level is known or `relative` is not a plain relative path.
    pub(crate) fn root_relative_path(&self, relative: &Path) -> PathBuf {
        match &self.root_prefix {
            Some(prefix) if is_plain_relative(relative) => {
                let mut joined = prefix.clone();
                for component in relative.components() {
                    if let Component::Normal(part) = component {
                        joined.push(part);
                    }
                }
                joined
            }
            _ => relative.to_path_buf(),
        }
    }

    /// [`CheckoutAnchor::relative_path`] as stable slash text without a
    /// leading `./`, the anchored counterpart of [`repository_display_path`].
    pub(crate) fn display_path(&self, root: &Path, file: &Path) -> String {
        let mut displayed = display_path(&self.relative_path(root, file));
        while let Some(stripped) = displayed.strip_prefix("./") {
            displayed = stripped.to_string();
        }
        displayed
    }
}

/// A nonempty relative path made only of plain names (and `.`), so joining
/// it under a prefix can never climb above that prefix.
fn is_plain_relative(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::Normal(_)))
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// Display-only spelling of a path for LSP messages and editor globs: lossy
/// for non-UTF-8 and `\` shown as `/` only on Windows. This is NOT an
/// identity key; use [`path_identity_key`] to compare or fingerprint paths.
pub(crate) fn path_display_lossy(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// Render a finding's file root-relative for machine consumers, tolerating
/// producer spelling drift: a canonicalized `\\?\X:` file still matches a
/// plain `--root`, and drive-letter case drift matches on Windows, so
/// committed-history reads and worktree reads render the same relative path
/// (#5254 item 6). A file that is not under the root — including a
/// `..` remainder that would resolve above it — or a relative root (which
/// keeps its spelling per [`repository_relative_path`]) falls back to the
/// full stable spelling rather than inventing a location.
pub(crate) fn repository_relative_path_text(root: &Path, file: &Path) -> String {
    repository_relative_path_text_with(root, file, cfg!(windows), host_paths_case_insensitive())
}

/// Test-only wrapper over [`repository_relative_path_text_with`] that ties
/// case-insensitivity to the `windows` flag, so both answers stay testable
/// anywhere (#4378).
#[cfg(test)]
pub(crate) fn repository_relative_path_text_on(root: &Path, file: &Path, windows: bool) -> String {
    repository_relative_path_text_with(root, file, windows, windows)
}

/// [`repository_relative_path_text_on`] with case-insensitivity decoupled from
/// the Windows separator/prefix rules, so a case-insensitive non-Windows host
/// (macOS) is testable anywhere.
pub(crate) fn repository_relative_path_text_with(
    root: &Path,
    file: &Path,
    windows: bool,
    case_insensitive: bool,
) -> String {
    // Fast path: host-native exact prefix. A relative root keeps its spelling
    // (it already names a path under the invoking directory), and an empty
    // remainder (file == root) falls through to the full spelling. Rootedness
    // is host-explicit like the rest of this function: `Path::is_absolute`
    // would call `/repo` relative on Windows. On Unix this path is also
    // byte-exact for non-UTF-8 paths, which never reach the lossy Windows
    // slow path below.
    if is_absolute_on(&root.to_string_lossy(), windows)
        && let Ok(relative) = file.strip_prefix(root)
        && !relative.as_os_str().is_empty()
        // `strip_prefix` is lexical: `/repo/../outside.rs` strips to
        // `../outside.rs`, which resolves outside the root. Any parent
        // component escapes, so only a clean remainder strips.
        && !relative
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return display_path_on(relative, windows);
    }
    if windows
        && let Some(relative) =
            strip_windows_root_prefix_text(&root.to_string_lossy(), &file.to_string_lossy())
    {
        // Re-encode through the shared stable renderer so `%` escaping
        // matches every other path rendering.
        return display_path_on(&PathBuf::from(relative), windows);
    }
    if !windows
        && case_insensitive
        && let Some(relative) = strip_case_insensitive_root(root, file)
    {
        return display_path_on(&relative, windows);
    }
    display_path_on(file, windows)
}

/// Component-wise, ASCII-case-insensitive root strip (ASCII-only by design:
/// it is a display-prefix strip that falls back to the full spelling, so a
/// non-ASCII case or NFC/NFD difference just keeps the absolute spelling) for an absolute
/// non-Windows root. The remainder keeps the file's own spelling and must be
/// non-empty and free of parent components. Rootedness is the POSIX rule, not
/// the native `Path::is_absolute`, which calls `/repo` relative on Windows.
fn strip_case_insensitive_root(root: &Path, file: &Path) -> Option<PathBuf> {
    if !is_absolute_on(&root.to_string_lossy(), false)
        || !is_absolute_on(&file.to_string_lossy(), false)
    {
        return None;
    }
    let mut file_components = file.components();
    for expected in root.components() {
        let actual = file_components.next()?;
        let same = match (expected, actual) {
            (Component::Normal(left), Component::Normal(right)) => left
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.to_string_lossy()),
            (left, right) => left == right,
        };
        if !same {
            return None;
        }
    }
    let relative: PathBuf = file_components.collect();
    (!relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_))))
    .then_some(relative)
}

/// Strip a Windows absolute root from a file across the spelling drift a
/// plain `strip_prefix` rejects: verbatim `\\?\X:` / `\\?\UNC\` prefixes in
/// either operand, mixed separators, and ASCII-case drift. String-level on
/// purpose: `Path::components` parses Windows prefixes only on Windows, so a
/// component implementation would be untestable in the Linux matrix, and the
/// non-Unix `stable_path_text` branch this feeds is itself lossy. Comparison
/// is segment-wise, so a root matches only whole leading segments and never
/// a longer sibling (`repo` vs `repo2`). `None` when the file is not under
/// the root, the root is not absolute, the remainder is empty, or the
/// remainder holds a `..` that would resolve above the root.
///
/// Case drift is ASCII-only by design (it only decides whether a display
/// prefix is stripped; a miss keeps the full spelling).
pub(crate) fn strip_windows_root_prefix_text(root_text: &str, file_text: &str) -> Option<String> {
    // Both sides must be absolute: a relative file whose first segments
    // happen to equal a UNC server/share (or a drive-relative `C:foo`
    // shape) must keep its spelling, not lose real components.
    let root_segments = windows_absolute_segments(root_text)?;
    let file_segments = windows_absolute_segments(file_text)?;
    if root_segments.len() >= file_segments.len() {
        return None;
    }
    for (root_segment, file_segment) in root_segments.iter().zip(file_segments.iter()) {
        if !root_segment.eq_ignore_ascii_case(file_segment) {
            return None;
        }
    }
    let remainder = &file_segments[root_segments.len()..];
    // A parent component in the remainder resolves above the root, so the
    // file is not under it: fall back to the full spelling.
    if remainder.iter().any(|segment| segment == "..") {
        return None;
    }
    Some(remainder.join("/"))
}

/// Split a Windows path into comparable segments: separators unified,
/// verbatim drive/UNC prefixes reduced to their plain form. Returns `None`
/// for anything that is not an absolute drive-letter or `//` path, so
/// relative inputs keep the fallback spelling. Other `//?/` forms keep their
/// spelling and can only match byte-identically.
fn windows_absolute_segments(path_text: &str) -> Option<Vec<String>> {
    let unified = path_text.replace('\\', "/");
    let plain = strip_windows_verbatim_prefix(&unified).unwrap_or(unified);
    let absolute = is_windows_drive_path(&plain) || plain.starts_with("//");
    if !absolute {
        return None;
    }
    Some(
        plain
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Reduce a verbatim prefix to its plain form: `//?/X:` becomes `X:`,
/// `//?/UNC/server/share` becomes `//server/share`. Any other `//?/` form
/// (and non-verbatim text) is returned unchanged.
pub(crate) fn strip_windows_verbatim_prefix(unified: &str) -> Option<String> {
    let rest = unified.strip_prefix("//?/")?;
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(rest.to_string());
    }
    // Byte-level compare: `rest[..4]` could split a UTF-8 sequence. A
    // successful match means the first four bytes are ASCII, so `rest[4..]`
    // is a char boundary.
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(b"UNC/") {
        return Some(format!("//{}", &rest[4..]));
    }
    None
}

/// Whether the path text is absolute on the named host. Lossy conversion is
/// safe here: rootedness depends on ASCII separators and drive letters only.
pub(crate) fn is_absolute_on(root_text: &str, windows: bool) -> bool {
    if !windows {
        return root_text.starts_with('/');
    }
    let unified = root_text.replace('\\', "/");
    let plain = strip_windows_verbatim_prefix(&unified).unwrap_or(unified);
    is_windows_drive_path(&plain) || plain.starts_with("//")
}

/// Whether the unified text starts with an absolute drive-letter root
/// (a drive letter, a colon, and a slash). A bare `X:` prefix is
/// drive-relative on Windows, not rooted.
fn is_windows_drive_path(unified: &str) -> bool {
    unified.len() >= 3
        && unified.as_bytes()[0].is_ascii_alphabetic()
        && unified.as_bytes()[1] == b':'
        && unified.as_bytes()[2] == b'/'
}

/// Render path-like text with stable slash separators for JSON and Markdown output.
pub(crate) fn display_path_text(path: &str) -> String {
    path.replace('\\', "/")
}

/// The one-line path spelling for human prose (#16455), defined beside the
/// terminal escape so the analysis producers that write recovery prose can use
/// it without importing the output layer.
pub(crate) use crate::terminal_text::prose_path_text;

mod name_sites;
pub(crate) use name_sites::NameSites;

/// The file paths a report built from many fragments can quote that hold a
/// line break. [`Self::keep_on_one_line`] respells each of them the way
/// [`prose_path_text`] does, where the finished text quotes it as a name
/// ([`NameSites`]). A test title is not a name of this kind: the fragment that
/// prints one spells it, so no title can change text it did not write.
#[derive(Default)]
pub(crate) struct LineBreakNames(std::collections::BTreeSet<String>);

impl LineBreakNames {
    /// The file names a set of findings can print.
    pub(crate) fn of_findings<'a>(
        root: &Path,
        findings: impl IntoIterator<Item = &'a crate::domain::Finding>,
    ) -> Self {
        let mut names = Self::default();
        for finding in findings {
            names.add_path(root, &finding.probe.location.file);
            for test in &finding.related_tests {
                names.add_path(root, &test.file);
            }
        }
        names
    }

    /// The root-relative spelling; [`NameSites::note_path`] covers the
    /// shorter spellings of it.
    pub(crate) fn add_path(&mut self, root: &Path, file: &Path) {
        let relative = repository_relative_path(root, file);
        let relative = relative.strip_prefix(".").unwrap_or(relative);
        for spelling in [
            relative.to_string_lossy().into_owned(),
            display_path(relative),
        ] {
            if spelling.contains(['\r', '\n']) {
                self.0.insert(spelling);
            }
        }
    }

    pub(crate) fn keep_on_one_line(&self, report: String) -> String {
        if self.0.is_empty() {
            return report;
        }
        let mut sites = NameSites::in_text(&report);
        for name in &self.0 {
            sites.note_path(name);
        }
        sites.kept_on_one_line()
    }
}

/// Compare output destinations after collapsing `.` / `..` so `--out ./a.json`
/// and `--out-jsonl a.json` are treated as the same file.
pub(crate) fn same_output_leaf(left: &Path, right: &Path) -> bool {
    normalize_output_leaf(left) == normalize_output_leaf(right)
}

/// Whether writing `output` would replace the file a command reads from
/// `input` (#14312). Filesystem identity decides: both paths must resolve and
/// their canonical paths must match, so an absolute spelling or a symlink to
/// the input is caught, and a `..` after a symlinked directory is not
/// collapsed lexically into a false match. A missing input has nothing to
/// replace (reports that tolerate one still write and warn), and a
/// destination that does not exist yet cannot be an existing input.
pub(crate) fn output_replaces_input(output: &Path, input: &Path) -> bool {
    match (std::fs::canonicalize(output), std::fs::canonicalize(input)) {
        (Ok(output), Ok(input)) => output == input,
        _ => false,
    }
}

fn normalize_output_leaf(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    // Display text uses slash separators even for Unix backslash filenames.
    // Destination identity must instead follow the host's native components.
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    let _ = out.pop();
                } else if !out.has_root() {
                    // A relative parent with no normal component to cancel
                    // still selects a different directory from the cwd.
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Render a path for human CLI display (`ripr init`, `ripr doctor`) with one
/// separator convention on the running host (#4378). See
/// [`human_path_text`].
pub(crate) fn human_path(path: &Path) -> String {
    human_path_text(&path.to_string_lossy(), cfg!(windows))
}

/// Human display rule for path text, pure over the host so both answers are
/// testable anywhere (#4378).
///
/// On Windows `\` is a separator: every `\` renders as `/` and a verbatim
/// prefix renders as its plain spelling, so a forward-slash argv prefix and a
/// joined suffix never mix separators in one path. Both reducible verbatim
/// forms fold here at the shared owner (#8754): `\\?\` before `<drive>:` and
/// `\\?\UNC\server\share`, whose plain spellings (`C:...` and
/// `\\server\share`) every shell accepts. Other verbatim forms
/// (`\\?\Volume{..}`, unknown device prefixes) have no plain spelling, so
/// they render exactly as given — one disclosed exception owned here, not a
/// per-call-site policy. On Unix `\` is an ordinary filename character, so
/// the text is returned unchanged; rewriting it would name a different file.
pub(crate) fn human_path_text(text: &str, windows: bool) -> String {
    if !windows {
        return text.to_string();
    }
    let unified = text.replace('\\', "/");
    match strip_windows_verbatim_prefix(&unified) {
        Some(plain) => plain,
        // A verbatim form with no plain spelling renders exactly as given.
        None if unified.starts_with("//?/") => text.to_string(),
        None => unified,
    }
}

/// A valid user-supplied alias can resolve to non-UTF-8 filesystem bytes.
/// Keep a lossless absolute alias in that case, without collapsing `..`:
/// its filesystem traversal still selects the diagnosed physical directory.
pub(crate) fn command_root_display(root: &Path, resolved: &Path) -> Result<String, String> {
    if resolved.to_str().is_some() {
        return Ok(human_path(resolved));
    }
    absolute_command_root_display(root)
}

pub(crate) fn absolute_command_root_display(root: &Path) -> Result<String, String> {
    let path = if root.is_absolute() {
        std::borrow::Cow::Borrowed(root)
    } else {
        let cwd = std::env::current_dir()
            .map_err(|error| format!("cannot bind the selected root to its directory: {error}"))?;
        std::borrow::Cow::Owned(cwd.join(root))
    };
    require_lossless_command_path(&path)?;
    Ok(human_path(&path))
}

fn require_lossless_command_path(path: &Path) -> Result<(), String> {
    path.to_str().map(|_| ()).ok_or_else(|| {
        "selected root cannot be represented losslessly in a command; rerun doctor from a UTF-8 parent using a UTF-8 alias".to_string()
    })
}

#[cfg(test)]
mod tests;
