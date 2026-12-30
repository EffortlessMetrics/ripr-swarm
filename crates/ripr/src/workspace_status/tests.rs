#![cfg(not(ripr_lib_test_skip = "workspace_status"))]
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[test]
fn root_error_code_text_matches_its_wire_code_and_root_source() -> Result<(), String> {
    for code in [
        RootErrorCode::CurrentDirectoryUnavailable,
        RootErrorCode::RootMissing,
        RootErrorCode::RootNotDirectory,
        RootErrorCode::RootCanonicalizeFailed,
        RootErrorCode::RepositoryMarkerMissing,
    ] {
        let wire = serde_json::to_value(code).map_err(|error| error.to_string())?;
        assert_eq!(wire, code.as_str(), "{code:?}");
    }
    let explicit = RootErrorCode::RepositoryMarkerMissing.cause(RootSource::Explicit);
    assert!(
        explicit.ends_with("found at the configured root"),
        "{explicit}"
    );
    assert!(explicit.contains("Cargo.toml") && explicit.contains("Makefile.PL"));
    let discovered = RootErrorCode::RepositoryMarkerMissing.cause(RootSource::Unavailable);
    assert!(discovered.ends_with("its ancestors"), "{discovered}");
    Ok(())
}

fn temporary_root(label: &str) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-mcp-workspace-status-{label}-{}-{counter}",
        std::process::id()
    ))
}

fn git_marker_probe(label: &str, setup: impl Fn(&Path)) -> Result<GitWorkTree, String> {
    let root = temporary_root(label);
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    setup(&root);
    let probed = git_work_tree_for(&root);
    let _ = std::fs::remove_dir_all(&root);
    Ok(probed)
}

/// The answer does not rest on how one Git version words its refusal.
#[test]
fn only_a_marker_that_leads_to_a_head_holds_a_repository() -> Result<(), String> {
    let base = temporary_root("holds-repository");
    let result = (|| -> std::io::Result<Vec<(&str, bool)>> {
        let make = |name: &str| -> std::io::Result<PathBuf> {
            let dir = base.join(name);
            std::fs::create_dir_all(&dir)?;
            Ok(dir)
        };
        let plain = make("plain")?;
        std::fs::create_dir_all(plain.join(".git"))?;
        std::fs::write(plain.join(".git/HEAD"), "ref: refs/heads/main\n")?;
        std::fs::create_dir_all(make("empty")?.join(".git"))?;
        std::fs::write(make("linked")?.join(".git"), "gitdir: ../plain/.git\n")?;
        std::fs::write(make("dangling")?.join(".git"), "gitdir: ../gone/.git\n")?;
        std::fs::write(make("text")?.join(".git"), "not a gitfile\n")?;
        make("none")?;
        Ok(["plain", "empty", "linked", "dangling", "text", "none"]
            .map(|name| (name, holds_repository(&base.join(name))))
            .to_vec())
    })();
    let _ = std::fs::remove_dir_all(&base);
    let found = result.map_err(|error| error.to_string())?;
    assert_eq!(
        found,
        [
            ("plain", true),
            ("empty", false),
            ("linked", true),
            ("dangling", false),
            ("text", false),
            ("none", false),
        ]
    );
    Ok(())
}

#[test]
fn git_marker_probe_accepts_directory_and_valid_gitfile_only() -> Result<(), String> {
    let directory = git_marker_probe("git-dir", |root| {
        let _ = std::fs::create_dir_all(root.join(".git"));
    })?;
    assert_eq!(directory, GitWorkTree::Detected);
    let gitfile = git_marker_probe("gitfile-ok", |root| {
        let _ = std::fs::write(root.join(".git"), "gitdir: ../main/.git/worktrees/w\n");
    })?;
    assert_eq!(gitfile, GitWorkTree::Detected);
    for (label, text) in [
        ("gitfile-empty", ""),
        ("gitfile-garbage", "not a gitfile\n"),
        ("gitfile-nopath", "gitdir:   \n"),
        ("gitfile-no-space", "gitdir:../main/.git/worktrees/w\n"),
        ("gitfile-second-line", "\ngitdir: x\n"),
    ] {
        let probed = git_marker_probe(label, |root| {
            let _ = std::fs::write(root.join(".git"), text);
        })?;
        assert_eq!(probed, GitWorkTree::MarkerInvalid, "{label}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn git_marker_probe_rejects_a_non_regular_marker_without_opening_it() -> Result<(), String> {
    // A FIFO `.git` would block File::open forever if it were opened.
    use std::os::unix::fs::FileTypeExt;
    // The setup must prove the marker really is a FIFO, or MarkerInvalid
    // could be produced by a missing marker for the wrong reason.
    let setup_outcome = std::cell::RefCell::new(Err("setup did not run".to_string()));
    let probed = git_marker_probe("gitfile-fifo", |root| {
        let marker = root.join(".git");
        let outcome = match std::process::Command::new("mkfifo").arg(&marker).status() {
            Err(error) => Err(format!("mkfifo: {error}")),
            Ok(status) if !status.success() => Err(format!("mkfifo failed: {status}")),
            Ok(_) => match std::fs::symlink_metadata(&marker) {
                Err(error) => Err(format!("marker metadata: {error}")),
                Ok(metadata) if !metadata.file_type().is_fifo() => {
                    Err("created .git marker is not a FIFO".to_string())
                }
                Ok(_) => Ok(()),
            },
        };
        *setup_outcome.borrow_mut() = outcome;
    })?;
    setup_outcome.into_inner()?;
    assert_eq!(probed, GitWorkTree::MarkerInvalid);
    Ok(())
}

#[test]
fn git_marker_probe_requires_the_space_after_gitdir() -> Result<(), String> {
    let no_space = git_marker_probe("gitfile-nospace-only", |root| {
        let _ = std::fs::write(root.join(".git"), "gitdir:/elsewhere\n");
    })?;
    assert_eq!(no_space, GitWorkTree::MarkerInvalid);
    let spaced = git_marker_probe("gitfile-spaced", |root| {
        let _ = std::fs::write(root.join(".git"), "gitdir: /elsewhere\n");
    })?;
    assert_eq!(spaced, GitWorkTree::Detected);
    Ok(())
}

#[test]
fn malformed_git_marker_is_serialized_and_limited_but_a_clean_one_is_absent() -> Result<(), String>
{
    let invalid = serde_json::to_value(Some(GitWorkTree::MarkerInvalid))
        .map_err(|error| error.to_string())?;
    assert_eq!(invalid, "marker_invalid");
    assert!(git_work_tree_is_clean(&Some(GitWorkTree::Detected)));
    assert!(!git_work_tree_is_clean(&Some(GitWorkTree::NotDetected)));
    assert!(!git_work_tree_is_clean(&Some(GitWorkTree::MarkerInvalid)));
    let limited = limitations(
        ProjectConfigState::BuiltInDefaultsOnly,
        Some(GitWorkTree::MarkerInvalid),
    );
    assert!(limited.iter().any(|text| text.contains("gitdir: <path>")));
    Ok(())
}

#[test]
fn ready_state_disavows_analysis_in_its_own_limitations() -> Result<(), String> {
    // #10540: the "ready means root discovery only" disavowal must ride
    // the served document, not only the tool description — a consumer of
    // structuredContent or the status resource never sees description text.
    let limited = limitations(ProjectConfigState::BuiltInDefaultsOnly, None);
    if !limited
        .iter()
        .any(|text| text.contains("workspace_state ready"))
    {
        return Err(format!(
            "ready-state disavowal must be a document limitation: {limited:?}"
        ));
    }
    Ok(())
}

#[test]
fn explicit_repository_root_is_hashed_and_never_serialized() -> Result<(), String> {
    let root = temporary_root("ready");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("ripr.toml"), "[analysis]\nmode = \"draft\"\n")
        .map_err(|error| error.to_string())?;

    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    let encoded = serde_json::to_string(&status).map_err(|error| error.to_string())?;
    let canonical = root
        .canonicalize()
        .map_err(|error| error.to_string())?
        .to_string_lossy()
        .into_owned();

    if status.workspace_state != WorkspaceState::Ready {
        return Err("expected a ready workspace status".to_string());
    }
    if status.configuration.project_config_state != ProjectConfigState::Loaded {
        return Err("a loadable ripr.toml must project the loaded posture".to_string());
    }
    let identity = status
        .configuration
        .project_config_identity
        .clone()
        .ok_or_else(|| "a loaded config must publish its text fingerprint".to_string())?;
    if !identity.starts_with("fnv1a64:") {
        return Err(format!(
            "project_config_identity must be the text fingerprint: {identity}"
        ));
    }
    if status.trust.project_config_trust != ProjectConfigTrust::NotEstablished
        || status.trust.effective_access != EffectiveAccess::ReadOnlyStatus
    {
        return Err("workspace launch must not imply project-configuration trust".to_string());
    }
    if encoded.contains(&canonical) {
        return Err("serialized status leaked the canonical root path".to_string());
    }
    if status
        .root
        .identity
        .as_deref()
        .is_none_or(|value| !value.starts_with("root:sha256:"))
    {
        return Err("root identity must be a bounded hash".to_string());
    }

    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

/// The `ripr.toml` limitation must follow the load posture (#6825):
/// absent for a loadable config (`loaded`), present only when a config
/// entry exists but cannot be read or parsed (`detected_not_loaded`),
/// and absent for a root without one and for an unavailable root.
#[test]
fn ripr_toml_limitation_is_reported_only_when_detected() -> Result<(), String> {
    const DETECTED: &str =
        "project-local ripr.toml is detected but not loaded by workspace discovery";
    let root = temporary_root("limitation");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"p\"\n")
        .map_err(|error| error.to_string())?;

    let without = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    if without.configuration.project_config_state != ProjectConfigState::BuiltInDefaultsOnly {
        return Err("a root without ripr.toml must use built-in defaults".to_string());
    }
    if without.limitations.contains(&DETECTED) {
        return Err(format!(
            "a root without ripr.toml must not claim one is detected: {:?}",
            without.limitations
        ));
    }

    // A loadable ripr.toml is loaded: no detected-not-loaded limitation.
    std::fs::write(root.join("ripr.toml"), "[analysis]\nmode = \"draft\"\n")
        .map_err(|error| error.to_string())?;
    let with = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    if with.configuration.project_config_state != ProjectConfigState::Loaded
        || with.limitations.contains(&DETECTED)
    {
        return Err(format!(
            "a loadable ripr.toml must project loaded without the limitation: {:?}",
            with.limitations
        ));
    }

    // A present but unparseable ripr.toml stays detected-not-loaded:
    // the refresh attempt fails closed with `config_invalid`.
    std::fs::write(root.join("ripr.toml"), "not valid toml =\n")
        .map_err(|error| error.to_string())?;
    let unreadable = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    if unreadable.configuration.project_config_state != ProjectConfigState::DetectedNotLoaded
        || !unreadable.limitations.contains(&DETECTED)
    {
        return Err(format!(
            "an unparseable ripr.toml must stay detected and not loaded: {:?}",
            unreadable.limitations
        ));
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;

    let missing = WorkspaceStatus::resolve_with_root(Some(root)).0;
    if missing.workspace_state != WorkspaceState::Unavailable
        || missing.limitations.contains(&DETECTED)
    {
        return Err(format!(
            "an unavailable root must not claim ripr.toml is detected: {:?}",
            missing.limitations
        ));
    }
    Ok(())
}

/// A dangling `ripr.toml` is present but unreadable: workspace status must
/// not claim built-in defaults, matching `load_for_root`.
#[cfg(unix)]
#[test]
fn dangling_ripr_toml_symlink_is_present_not_built_in_defaults() -> Result<(), String> {
    const DETECTED: &str =
        "project-local ripr.toml is detected but not loaded by workspace discovery";
    let root = temporary_root("dangling-config");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink("no-such-target.toml", root.join("ripr.toml"))
        .map_err(|error| error.to_string())?;

    let load_error = match crate::config::load_for_root(&root) {
        Ok(_) => {
            return Err("load_for_root must refuse a dangling ripr.toml".to_string());
        }
        Err(error) => error,
    };
    if !load_error.contains("ripr.toml") {
        return Err(format!(
            "load_for_root must name ripr.toml for a dangling link: {load_error}"
        ));
    }

    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    if status.configuration.project_config_state != ProjectConfigState::DetectedNotLoaded {
        return Err(format!(
            "a dangling ripr.toml must be present, not {:?}: {:?}",
            status.configuration.project_config_state, status.limitations
        ));
    }
    if !status.limitations.contains(&DETECTED) {
        return Err(format!(
            "a dangling ripr.toml must not be described as built-in defaults: {:?}",
            status.limitations
        ));
    }

    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn invalid_explicit_root_fails_closed_without_path_disclosure() -> Result<(), String> {
    let root = temporary_root("missing");
    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;
    let encoded = serde_json::to_string(&status).map_err(|error| error.to_string())?;

    if status.workspace_state != WorkspaceState::Unavailable {
        return Err("missing root must be unavailable".to_string());
    }
    if status.root.error_code != Some(RootErrorCode::RootMissing) {
        return Err("missing root must carry root_missing".to_string());
    }
    let rejected_root = root.to_string_lossy();
    if encoded.contains(rejected_root.as_ref()) {
        return Err("unavailable status leaked the rejected path".to_string());
    }
    Ok(())
}

#[test]
fn git_only_repository_root_is_a_valid_marker() -> Result<(), String> {
    let root = temporary_root("git-only");
    std::fs::create_dir_all(root.join(".git")).map_err(|error| error.to_string())?;

    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;

    if status.workspace_state != WorkspaceState::Ready {
        return Err("a .git-only repository must not be rejected as unmarked".to_string());
    }
    if status.root.repository_markers != [".git".to_string()] {
        return Err(format!(
            ".git must be reported as the repository marker: {:?}",
            status.root.repository_markers
        ));
    }
    if status.root.error_code.is_some() {
        return Err("a validated .git-only root must not carry an error code".to_string());
    }

    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn gitfile_repository_root_is_a_valid_marker() -> Result<(), String> {
    // Worktrees and submodules keep `.git` as a file pointing at the
    // real metadata directory.
    let root = temporary_root("gitfile");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(root.join(".git"), "gitdir: /elsewhere\n").map_err(|error| error.to_string())?;

    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;

    if status.workspace_state != WorkspaceState::Ready {
        return Err("a gitfile-only repository must not be rejected as unmarked".to_string());
    }
    if status.root.repository_markers != [".git".to_string()] {
        return Err(format!(
            ".git must be reported as the repository marker: {:?}",
            status.root.repository_markers
        ));
    }

    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn project_root_still_reports_file_markers_alongside_git() -> Result<(), String> {
    let root = temporary_root("git-and-project");
    std::fs::create_dir_all(root.join(".git")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;

    let status = WorkspaceStatus::resolve_with_root(Some(root.clone())).0;

    if status.workspace_state != WorkspaceState::Ready {
        return Err("a .git plus project-file root must stay ready".to_string());
    }
    if status.root.repository_markers != [".git".to_string(), "Cargo.toml".to_string()] {
        return Err(format!(
            ".git and the project file must both be reported: {:?}",
            status.root.repository_markers
        ));
    }

    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}
