use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(crate) const WORKSPACE_STATUS_SCHEMA_VERSION: &str = "ripr-workspace-status-v1";
const REPOSITORY_MARKERS: &[&str] = &[
    ".git",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "Makefile.PL",
    "Build.PL",
    "cpanfile",
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkspaceStatus {
    pub(crate) schema_version: &'static str,
    pub(crate) workspace_state: WorkspaceState,
    pub(crate) root: RootStatus,
    pub(crate) configuration: ConfigurationStatus,
    pub(crate) trust: TrustStatus,
    pub(crate) authority: AuthorityStatus,
    pub(crate) claim_boundary: &'static str,
    pub(crate) limitations: Vec<&'static str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkspaceState {
    Ready,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct RootStatus {
    pub(crate) state: RootState,
    pub(crate) source: RootSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) identity: Option<String>,
    pub(crate) repository_markers: Vec<String>,
    /// Git marker probe for the root, serialized only when it is a problem so
    /// a root with a usable marker keeps the unchanged v1 shape: `not_detected`
    /// (no `.git` entry at the root or an ancestor) or `marker_invalid` (the
    /// nearest `.git` is neither a directory nor a gitfile whose first line is
    /// `gitdir: <path>`). Either way every diff-scoped analysis fails closed in
    /// `ripr_refresh`. Absence means a plausible marker exists, not that Git
    /// accepted it. Absent for an unavailable root.
    #[serde(skip_serializing_if = "git_work_tree_is_clean")]
    pub(crate) git_work_tree: Option<GitWorkTree>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error_code: Option<RootErrorCode>,
    /// What Git already holds around an explicit root refused for having no
    /// repository marker, so no next step says `git init` there. Carries
    /// absolute paths, so it is never serialized.
    #[serde(skip)]
    pub(crate) unmarked: Option<UnmarkedRoot>,
}

/// A marker-less explicit root where `git init` would nest a second
/// repository or do nothing (#20434).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum UnmarkedRoot {
    /// A directory below the repository root held here.
    InsideRepository(PathBuf),
    /// The bare repository at the path held here.
    BareRepository(PathBuf),
}

impl RootStatus {
    /// The path-free next step for a refused root: [`RootErrorCode::next_step`]
    /// unless Git already holds a repository there.
    pub(crate) fn next_step(&self, code: RootErrorCode) -> &'static str {
        match self.unmarked {
            Some(UnmarkedRoot::InsideRepository(_)) => {
                "pass `--root` the enclosing repository's top-level directory; this root is already inside that repository"
            }
            Some(UnmarkedRoot::BareRepository(_)) => {
                "this is a bare repository with no checked-out source; pass `--root` a work tree of it"
            }
            None => code.next_step(self.source),
        }
    }
}

/// How long each repository question may take; doctor gives its tools the
/// same.
const UNMARKED_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Git's own answer decides what holds a marker-less root: an empty `.git`
/// directory or a dangling gitfile is not a repository, and
/// `GIT_CEILING_DIRECTORIES` bounds the walk. The marker walk answers only
/// when Git gives no verdict: it cannot run, it refuses a repository it found
/// (ownership), or the root is inside a `.git` directory.
/// How Git words a dangling gitfile changes between versions, so the walk
/// checks that itself ([`holds_repository`]).
fn unmarked_root(root: &Path) -> Option<UnmarkedRoot> {
    let ask = |args: &[&str]| {
        crate::git::run_git_discovery_probe(root, args, UNMARKED_PROBE_TIMEOUT).ok()
    };
    // A root inside a bare repository (`refs/`, `hooks/`) is that repository,
    // so it is named by its Git directory, not by the configured root.
    if let Some(output) = ask(&["rev-parse", "--is-bare-repository", "--absolute-git-dir"])
        && output.status.success()
        && let Some(git_dir) = output.stdout.strip_prefix(b"true\n").and_then(printed_path)
    {
        return Some(UnmarkedRoot::BareRepository(git_dir));
    }
    if let Some(output) = ask(&["rev-parse", "--show-toplevel"]) {
        if output.status.success() {
            let top = printed_path(&output.stdout)?.canonicalize().ok()?;
            return (top != root && root.starts_with(&top))
                .then_some(UnmarkedRoot::InsideRepository(top));
        }
        if String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
            return None;
        }
    }
    root.ancestors()
        .skip(1)
        .find(|ancestor| {
            holds_repository(ancestor) && git_work_tree_for(ancestor) == GitWorkTree::Detected
        })
        .map(|ancestor| UnmarkedRoot::InsideRepository(ancestor.to_path_buf()))
}

/// Whether `dir/.git` leads to a repository: a directory with a `HEAD`, or a
/// gitfile whose target has one. An entry that is there but can't be read
/// counts, because Git may only refuse it to this user.
fn holds_repository(dir: &Path) -> bool {
    let marker = dir.join(".git");
    let has_head = |git_dir: &Path| match std::fs::symlink_metadata(git_dir.join("HEAD")) {
        Ok(_) => true,
        Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
    };
    if marker.is_dir() {
        return has_head(&marker);
    }
    match std::fs::read_to_string(&marker) {
        Ok(text) => text
            .strip_prefix("gitdir:")
            .is_some_and(|target| has_head(&dir.join(target.trim()))),
        Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

/// One path as Git prints it, kept as bytes on Unix so a name that is not
/// UTF-8 still names its directory.
fn printed_path(stdout: &[u8]) -> Option<PathBuf> {
    let line = stdout.strip_suffix(b"\n").unwrap_or(stdout);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(line)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(line).ok().map(PathBuf::from)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GitWorkTree {
    Detected,
    NotDetected,
    MarkerInvalid,
}

fn git_work_tree_is_clean(value: &Option<GitWorkTree>) -> bool {
    matches!(value, None | Some(GitWorkTree::Detected))
}

/// Bounded read of a gitfile's first line.
const GITFILE_PROBE_BYTES: u64 = 4096;

/// Probe the nearest `.git` entry at the root or an ancestor. A directory is
/// a marker; a gitfile (worktrees, submodules) must start with
/// `gitdir: <path>`, otherwise Git itself refuses it, so it is
/// `marker_invalid` rather than a work tree. A marker probe, not a Git
/// invocation: it can only under-report exotic layouts (`GIT_DIR`), and
/// refresh remains the authority.
fn git_work_tree_for(root: &Path) -> GitWorkTree {
    use std::io::Read;
    for ancestor in root.ancestors() {
        let marker = ancestor.join(".git");
        let Ok(metadata) = std::fs::metadata(&marker) else {
            if std::fs::symlink_metadata(&marker).is_ok() {
                return GitWorkTree::MarkerInvalid;
            }
            continue;
        };
        if metadata.is_dir() {
            return GitWorkTree::Detected;
        }
        // Only a regular file can be a gitfile; opening a FIFO or device
        // would block or misread, and Git refuses it either way.
        if !metadata.is_file() {
            return GitWorkTree::MarkerInvalid;
        }
        let mut head = Vec::new();
        let read = std::fs::File::open(&marker)
            .and_then(|file| file.take(GITFILE_PROBE_BYTES).read_to_end(&mut head));
        if read.is_err() {
            return GitWorkTree::MarkerInvalid;
        }
        let text = String::from_utf8_lossy(&head);
        let first = text.lines().next().unwrap_or_default();
        let valid = first
            .strip_prefix("gitdir: ")
            .is_some_and(|path| !path.trim().is_empty());
        return if valid {
            GitWorkTree::Detected
        } else {
            GitWorkTree::MarkerInvalid
        };
    }
    GitWorkTree::NotDetected
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RootState {
    Validated,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RootSource {
    Explicit,
    CurrentDirectory,
    AncestorDiscovery,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RootErrorCode {
    CurrentDirectoryUnavailable,
    RootMissing,
    RootNotDirectory,
    RootCanonicalizeFailed,
    RepositoryMarkerMissing,
}

impl RootErrorCode {
    /// Stable wire code, as serialized in `root.error_code`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::CurrentDirectoryUnavailable => "current_directory_unavailable",
            Self::RootMissing => "root_missing",
            Self::RootNotDirectory => "root_not_directory",
            Self::RootCanonicalizeFailed => "root_canonicalize_failed",
            Self::RepositoryMarkerMissing => "repository_marker_missing",
        }
    }

    /// The cause a person or model can act on. An explicit root is checked
    /// by itself; only a discovered root searches ancestors.
    pub(crate) fn cause(self, source: RootSource) -> String {
        match self {
            Self::CurrentDirectoryUnavailable => {
                "the server's current directory could not be read".to_string()
            }
            Self::RootMissing => "the configured root does not exist".to_string(),
            Self::RootNotDirectory => "the configured root is not a directory".to_string(),
            Self::RootCanonicalizeFailed => "the configured root could not be resolved".to_string(),
            Self::RepositoryMarkerMissing => {
                let place = if source == RootSource::Explicit {
                    "at the configured root"
                } else {
                    "at the current directory or its ancestors"
                };
                format!(
                    "no repository marker ({}) was found {place}",
                    REPOSITORY_MARKERS.join(", ")
                )
            }
        }
    }
}

impl RootErrorCode {
    /// The concrete next step for this cause, so an operator is never told
    /// only that the root is unusable (#9895). Paired with [`Self::cause`].
    pub(crate) fn next_step(self, source: RootSource) -> &'static str {
        match self {
            Self::CurrentDirectoryUnavailable => {
                "start the server from a readable directory, or pass `--root <repository>`"
            }
            Self::RootMissing => {
                "check the path for typos, or pass `--root` an existing repository directory"
            }
            Self::RootNotDirectory => {
                "pass `--root` the repository directory itself, not a file inside it"
            }
            Self::RootCanonicalizeFailed => {
                "check that the path is readable and not a broken symlink, then pass it again"
            }
            Self::RepositoryMarkerMissing if source == RootSource::Explicit => {
                "pass `--root` the repository's top-level directory, or run `git init` there"
            }
            Self::RepositoryMarkerMissing => {
                "start the server inside a repository, or pass `--root <repository>`"
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ConfigurationStatus {
    pub(crate) project_config_state: ProjectConfigState,
    /// The fingerprint of the exact loaded `ripr.toml` text, present only
    /// when `project_config_state` is `loaded` (#6825).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) project_config_identity: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectConfigState {
    BuiltInDefaultsOnly,
    DetectedNotLoaded,
    /// A `ripr.toml` was found and loaded: the analysis path now consumes
    /// it (#6825). `project_config_identity` carries its text fingerprint.
    Loaded,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TrustStatus {
    pub(crate) project_config_trust: ProjectConfigTrust,
    pub(crate) effective_access: EffectiveAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectConfigTrust {
    NotEstablished,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EffectiveAccess {
    ReadOnlyStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AuthorityStatus {
    pub(crate) source_edit_capability: NoAuthority,
    pub(crate) verification_execution_capability: NoAuthority,
    pub(crate) mutation_execution_capability: NoAuthority,
    pub(crate) model_provider: NoAuthority,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoAuthority {
    None,
}

impl WorkspaceStatus {
    /// Resolve the status and retain the validated canonical root path for
    /// in-process consumers that must operate from the same root (the MCP
    /// refresh path runs the shared check authority from it). The path is
    /// process-local state only: the serialized status document keeps the
    /// hashed identity and never carries an absolute path.
    pub(crate) fn resolve_with_root(explicit_root: Option<PathBuf>) -> (Self, Option<PathBuf>) {
        let resolved = resolve_root(explicit_root);
        let workspace_state = if resolved.root.state == RootState::Validated {
            WorkspaceState::Ready
        } else {
            WorkspaceState::Unavailable
        };
        let git_work_tree = resolved.root.git_work_tree;
        let configuration = ConfigurationStatus {
            project_config_state: resolved.project_config_state,
            project_config_identity: resolved.project_config_identity,
        };

        let status = Self {
            schema_version: WORKSPACE_STATUS_SCHEMA_VERSION,
            workspace_state,
            root: resolved.root,
            configuration,
            trust: TrustStatus {
                project_config_trust: ProjectConfigTrust::NotEstablished,
                effective_access: EffectiveAccess::ReadOnlyStatus,
            },
            authority: AuthorityStatus {
                source_edit_capability: NoAuthority::None,
                verification_execution_capability: NoAuthority::None,
                mutation_execution_capability: NoAuthority::None,
                model_provider: NoAuthority::None,
            },
            claim_boundary: concat!(
                "Read-only static workspace discovery. This surface does not edit source, ",
                "execute verification or mutation, load project-local provider configuration, ",
                "or claim runtime correctness."
            ),
            limitations: limitations(resolved.project_config_state, git_work_tree),
        };
        (status, resolved.canonical_root)
    }
}

impl WorkspaceStatus {
    /// This status with the configuration a later analysis of the same root
    /// loaded, limitations included.
    pub(crate) fn with_configuration(mut self, configuration: ConfigurationStatus) -> Self {
        self.limitations = limitations(configuration.project_config_state, self.root.git_work_tree);
        self.configuration = configuration;
        self
    }
}

/// The `ripr.toml` line is a fact about this root, not a constant: a cold
/// agent on a Python or TypeScript repository without `ripr.toml` read
/// "ripr.toml is detected" and went looking for a file that was not there.
fn limitations(
    project_config_state: ProjectConfigState,
    git_work_tree: Option<GitWorkTree>,
) -> Vec<&'static str> {
    let mut limitations =
        vec!["workspace identity is host-local and not a portable repository identifier"];
    if project_config_state == ProjectConfigState::DetectedNotLoaded {
        limitations
            .push("project-local ripr.toml is detected but not loaded by workspace discovery");
    }
    match git_work_tree {
        Some(GitWorkTree::NotDetected) => limitations.push(
            "no Git work tree contains this root; ripr_refresh needs one to compute the diff and will fail closed until the root is inside a repository (git init, or restart with --root at a repository)",
        ),
        Some(GitWorkTree::MarkerInvalid) => limitations.push(
            "the nearest .git entry is not a directory or a `gitdir: <path>` gitfile, so Git will not accept it as a work tree; ripr_refresh will fail closed until it is repaired",
        ),
        Some(GitWorkTree::Detected) | None => {}
    }
    limitations.extend([
        "client launch does not establish project-configuration trust",
        "status does not run analysis or refresh evidence",
        // #10540: `ready` names root discovery only. The tool description
        // carries this disavowal, but a consumer reading the document alone
        // (structuredContent or the status resource) must see it here too.
        "workspace_state ready means only that a repository root was discovered — not that analysis ran or that no issues were found; call ripr_refresh to analyze",
    ]);
    limitations
}

struct ResolvedRoot {
    root: RootStatus,
    project_config_state: ProjectConfigState,
    /// The fingerprint of the loaded `ripr.toml` text; `Some` only with
    /// [`ProjectConfigState::Loaded`] (#6825). Never part of the "no config
    /// file" and "unreadable config" states.
    project_config_identity: Option<String>,
    /// The validated canonical root path, retained process-locally for
    /// in-process consumers (MCP refresh). Always `None` for an unavailable
    /// root and never part of the serialized status document.
    canonical_root: Option<PathBuf>,
}

fn resolve_root(explicit_root: Option<PathBuf>) -> ResolvedRoot {
    match explicit_root {
        Some(root) => validate_root(root, RootSource::Explicit),
        None => match std::env::current_dir() {
            Ok(current_dir) => discover_root(current_dir),
            Err(_error) => unavailable_root(RootErrorCode::CurrentDirectoryUnavailable),
        },
    }
}

fn discover_root(current_dir: PathBuf) -> ResolvedRoot {
    let mut candidate = current_dir.as_path();
    let mut nearest_project_root = None;
    let mut first = true;
    loop {
        if candidate.join(".git").exists() {
            let source = if first {
                RootSource::CurrentDirectory
            } else {
                RootSource::AncestorDiscovery
            };
            return validate_root(candidate.to_path_buf(), source);
        }
        if nearest_project_root.is_none() && has_non_git_repository_marker(candidate) {
            let source = if first {
                RootSource::CurrentDirectory
            } else {
                RootSource::AncestorDiscovery
            };
            nearest_project_root = Some((candidate.to_path_buf(), source));
        }
        let Some(parent) = candidate.parent() else {
            return match nearest_project_root {
                Some((root, source)) => validate_root(root, source),
                None => unavailable_root(RootErrorCode::RepositoryMarkerMissing),
            };
        };
        candidate = parent;
        first = false;
    }
}

fn validate_root(root: PathBuf, source: RootSource) -> ResolvedRoot {
    if !root.exists() {
        return unavailable_root_with_source(source, RootErrorCode::RootMissing);
    }
    if !root.is_dir() {
        return unavailable_root_with_source(source, RootErrorCode::RootNotDirectory);
    }
    let canonical = match root.canonicalize() {
        Ok(canonical) => canonical,
        Err(_error) => {
            return unavailable_root_with_source(source, RootErrorCode::RootCanonicalizeFailed);
        }
    };
    let markers = repository_markers(&canonical);
    if markers.is_empty() {
        let mut refused =
            unavailable_root_with_source(source, RootErrorCode::RepositoryMarkerMissing);
        if source == RootSource::Explicit {
            refused.root.unmarked = unmarked_root(&canonical);
        }
        return refused;
    }
    // The analysis path consumes the workspace's own configuration, so the
    // status projects the honest posture (#6825): `loaded` with the text
    // fingerprint when a config resolves, `detected_not_loaded` when a
    // config entry is present but cannot be read or parsed (the refresh
    // attempt fails closed), and built-in defaults when no config entry
    // exists at all — including feature-gated language auto-enable
    // refusals, which stay file-state facts here and disclose themselves
    // at analysis time.
    let (project_config_state, project_config_identity) =
        match crate::config::load_for_root(&canonical) {
            Ok(config) => match crate::config::loaded_config_identity(&config) {
                Some(identity) => (ProjectConfigState::Loaded, Some(identity)),
                None => (ProjectConfigState::BuiltInDefaultsOnly, None),
            },
            Err(_) if crate::config::config_discovered_for_root(&canonical) => {
                (ProjectConfigState::DetectedNotLoaded, None)
            }
            Err(_) => (ProjectConfigState::BuiltInDefaultsOnly, None),
        };
    ResolvedRoot {
        root: RootStatus {
            state: RootState::Validated,
            source,
            identity: Some(root_identity(&canonical)),
            repository_markers: markers,
            git_work_tree: Some(git_work_tree_for(&canonical)),
            error_code: None,
            unmarked: None,
        },
        project_config_state,
        project_config_identity,
        canonical_root: Some(canonical),
    }
}

fn unavailable_root(error_code: RootErrorCode) -> ResolvedRoot {
    unavailable_root_with_source(RootSource::Unavailable, error_code)
}

fn unavailable_root_with_source(source: RootSource, error_code: RootErrorCode) -> ResolvedRoot {
    ResolvedRoot {
        root: RootStatus {
            state: RootState::Unavailable,
            source,
            identity: None,
            repository_markers: Vec::new(),
            git_work_tree: None,
            error_code: Some(error_code),
            unmarked: None,
        },
        project_config_state: ProjectConfigState::Unavailable,
        project_config_identity: None,
        canonical_root: None,
    }
}

fn has_non_git_repository_marker(root: &Path) -> bool {
    // Project markers are files; an empty directory named `Cargo.toml` is
    // not a usable project (#3525 review). `.git` keeps its file-or-dir
    // handling elsewhere.
    REPOSITORY_MARKERS
        .iter()
        .filter(|marker| **marker != ".git")
        .any(|marker| root.join(marker).is_file())
}

fn repository_markers(root: &Path) -> Vec<String> {
    REPOSITORY_MARKERS
        .iter()
        .filter(|marker| {
            // `.git` counts file-or-dir (worktrees and submodules use a
            // gitfile); project markers stay file-only (#3927). Discovery
            // already stops at `.git` ancestors, so validation must accept
            // a root chosen for `.git` alone.
            if **marker == ".git" {
                root.join(".git").exists()
            } else {
                root.join(marker).is_file()
            }
        })
        .map(|marker| (*marker).to_string())
        .collect()
}

fn root_identity(root: &Path) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

    let normalized = root.to_string_lossy().replace('\\', "/");
    let digest = Sha256::digest(normalized.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    format!("root:sha256:{hex}")
}

#[cfg(test)]
mod tests;
