#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
//! A fresh clone or a CI job has no package on disk, so offline Cargo refuses
//! the resolved graph. Every fixture depends on a crate no registry has, which
//! forces that refusal on any machine, and runs the real Cargo.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

const NEVER_PUBLISHED: &str = "ripr-control-never-published";
const MEMBER: &str = "\
[package]
name = 'member'
version = '0.1.0'
edition = '2024'
[dependencies]
serde_json = '1'
ripr-control-never-published = '1'
";
const LOCK_MEMBER: &str = "\
[[package]]
name = 'member'
version = '0.1.0'
dependencies = ['ripr-control-never-published', 'serde_json']
";

struct Workspace(PathBuf);

impl Workspace {
    fn new(member: &str, lock_member: &str, extra_lock: &str) -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-lock-proof-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        let workspace = Self(root.canonicalize().map_err(|error| error.to_string())?);
        let (version, checksum) = AUDITED_JSON_RELEASES
            .last()
            .ok_or("no audited serde_json release")?;
        let lock = format!(
            "version = 4\n{lock_member}\
             [[package]]\nname = 'plain'\nversion = '0.1.0'\n\
             [[package]]\nname = '{NEVER_PUBLISHED}'\nversion = '1.0.0'\nsource = '{SOURCE}'\n\
             checksum = '{}'\n\
             [[package]]\nname = 'serde_json'\nversion = '{version}'\nsource = '{SOURCE}'\n\
             checksum = '{checksum}'\n{extra_lock}",
            "0".repeat(64)
        );
        for (path, contents) in [
            (
                "Cargo.toml",
                "[workspace]\nmembers = ['member', 'plain']\nresolver = '3'\n",
            ),
            ("Cargo.lock", lock.as_str()),
            ("member/Cargo.toml", member),
            ("member/src/lib.rs", ""),
            (
                "plain/Cargo.toml",
                "[package]\nname = 'plain'\nversion = '0.1.0'\nedition = '2024'\n",
            ),
            ("plain/src/lib.rs", ""),
        ] {
            let path = workspace.0.join(path);
            std::fs::create_dir_all(path.parent().ok_or("fixture path without parent")?)
                .map_err(|error| error.to_string())?;
            std::fs::write(path, contents).map_err(|error| error.to_string())?;
        }
        Ok(workspace)
    }

    /// Whether `member/src/lib.rs` may trust `json!`. The refused graph is
    /// asserted first, so no case passes by reading a resolved one.
    fn member_trusted(&self) -> Result<bool, String> {
        match platform_metadata_probe(&self.0, None) {
            Err(MetadataProbeFailure::UnsuccessfulExit(Some(_))) => {}
            other => return Err(format!("the graph must be refused, got {other:?}")),
        }
        Ok(verified_json_identity(&self.0)
            .is_some_and(|identity| identity.admits_file(&self.0, Path::new("member/src/lib.rs"))))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn lockfile_proves_the_member_edge_without_any_downloaded_package() -> Result<(), String> {
    let workspace = Workspace::new(MEMBER, LOCK_MEMBER, "")?;
    assert!(workspace.member_trusted()?);
    let identity = verified_json_identity(&workspace.0).ok_or("identity refused")?;
    assert!(
        !identity.admits_file(&workspace.0, Path::new("plain/src/lib.rs")),
        "a member that does not depend on serde_json gains nothing"
    );
    assert!(identity.snapshot_matches(&workspace.0));
    Ok(())
}

#[test]
fn lockfile_proof_refuses_a_declaration_it_cannot_bind() -> Result<(), String> {
    for (case, declaration) in [
        ("requirement the locked version misses", "serde_json = '2'"),
        (
            "optional",
            "serde_json = { version = '1', optional = true }",
        ),
        (
            "renamed",
            "json = { package = 'serde_json', version = '1' }",
        ),
        (
            "conditional",
            "[target.'cfg(any())'.dependencies]\nserde_json = '1'",
        ),
        (
            "dependency the lock lacks",
            "serde_json = '1'\nunlocked = '1'",
        ),
    ] {
        // The conditional table must come last.
        let member = format!(
            "{}{declaration}\n",
            MEMBER.replace("serde_json = '1'\n", "")
        );
        let workspace = Workspace::new(&member, LOCK_MEMBER, "")?;
        assert!(!workspace.member_trusted()?, "{case} must stay refused");
    }
    Ok(())
}

#[test]
fn lockfile_proof_refuses_a_lock_that_does_not_settle_the_edge() -> Result<(), String> {
    let second = format!(
        "[[package]]\nname = 'serde_json'\nversion = '0.9.0'\nsource = '{SOURCE}'\n\
         checksum = '{}'\n",
        "1".repeat(64)
    );
    for (case, lock_member, extra) in [
        (
            "no edge",
            LOCK_MEMBER.replace(", 'serde_json'", ""),
            String::new(),
        ),
        (
            "another member version",
            LOCK_MEMBER.replace("0.1.0", "0.2.0"),
            String::new(),
        ),
        ("no member entry", String::new(), String::new()),
        ("two locked releases", LOCK_MEMBER.to_string(), second),
    ] {
        let workspace = Workspace::new(MEMBER, &lock_member, &extra)?;
        assert!(!workspace.member_trusted()?, "{case} must stay refused");
    }
    // The checksum still binds the audited release.
    let workspace = Workspace::new(MEMBER, LOCK_MEMBER, "")?;
    let path = workspace.0.join("Cargo.lock");
    let lock = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let (_, checksum) = AUDITED_JSON_RELEASES
        .last()
        .ok_or("no audited serde_json release")?;
    std::fs::write(&path, lock.replace(checksum, &"2".repeat(64)))
        .map_err(|error| error.to_string())?;
    assert!(!workspace.member_trusted()?, "another checksum");
    Ok(())
}

#[test]
fn one_lockfile_is_parsed_once_for_every_directory_and_crate() -> Result<(), String> {
    // #11613: a check asks about each directory and crate name, and parsed
    // the whole lockfile again for every one.
    let workspace = Workspace::new(MEMBER, LOCK_MEMBER, "")?;
    let root = &workspace.0;
    let last = LastLockfile::new();
    let count = |directory: &str, name: &str| {
        locked_packages_with(&last, &root.join(directory), name).map(|packages| packages.len())
    };
    let before = LOCKFILE_PARSES.with(std::cell::Cell::get);
    let parses = || LOCKFILE_PARSES.with(std::cell::Cell::get) - before;
    for directory in ["", "member", "member/src", "plain"] {
        assert_eq!(count(directory, "serde_json"), Some(1), "{directory}");
        assert_eq!(count(directory, "plain"), Some(1), "{directory}");
        assert_eq!(count(directory, "absent"), Some(0), "{directory}");
    }
    assert_eq!(parses(), 1, "twelve questions about one lockfile");
    // An edited lockfile answers for itself, and so does a broken one.
    let lock = root.join("Cargo.lock");
    std::fs::write(&lock, "version = 4\n").map_err(|error| error.to_string())?;
    assert_eq!(count("member", "serde_json"), None);
    std::fs::write(&lock, "[[package]]\nname = 'absent'\n").map_err(|error| error.to_string())?;
    assert_eq!(count("member", "serde_json"), Some(0));
    assert_eq!(count("member", "absent"), Some(1));
    std::fs::write(&lock, "not a lockfile").map_err(|error| error.to_string())?;
    assert_eq!(count("member", "absent"), None);
    assert_eq!(parses(), 4, "each new text is parsed once");
    Ok(())
}
