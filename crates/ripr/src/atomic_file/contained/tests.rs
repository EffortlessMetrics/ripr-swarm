//! #6688: a directory swapped for a link after the containment check must not
//! redirect a write out of the workspace.

use super::ContainedFile;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

struct Fixture {
    base: PathBuf,
    ws: PathBuf,
    outside: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        let sequence =
            super::super::TEMP_FILE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ripr-contained-{label}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let ws = base.join("ws");
        let outside = base.join("outside");
        std::fs::create_dir_all(ws.join("tests")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
        Ok(Self { base, ws, outside })
    }

    /// The race the issue names: after the check, `ws/tests` becomes a link to
    /// a directory outside the workspace. The checked directory survives as
    /// `ws/moved`.
    fn swap_tests_for_outside_link(&self) -> Result<(), String> {
        std::fs::rename(self.ws.join("tests"), self.ws.join("moved")).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&self.outside, self.ws.join("tests")).map_err(|e| e.to_string())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[test]
fn create_new_after_a_parent_swap_stays_in_the_checked_directory() -> Result<(), String> {
    let fx = Fixture::new("create")?;
    let target = ContainedFile::open(&fx.ws, Path::new("tests/a.rs"), false, "test stub")?;
    fx.swap_tests_for_outside_link()?;
    // Control: the scenario is real. A path-based writer now lands outside.
    super::super::create_new(&fx.ws.join("tests/control.rs"), b"leak")
        .map_err(|e| format!("{e:?}"))?;
    assert!(
        fx.outside.join("control.rs").exists(),
        "path writer follows the swapped link"
    );

    target
        .create_new(b"#[test]\nfn t() {}\n")
        .map_err(|e| e.to_string())?;
    assert!(
        !fx.outside.join("a.rs").exists(),
        "nothing may be written through the link"
    );
    assert_eq!(
        std::fs::read_to_string(fx.ws.join("moved/a.rs")).map_err(|e| e.to_string())?,
        "#[test]\nfn t() {}\n"
    );
    Ok(())
}

#[test]
fn read_and_replace_after_a_parent_swap_stay_in_the_checked_directory() -> Result<(), String> {
    let fx = Fixture::new("replace")?;
    write(&fx.ws.join("tests/it.rs"), "inside\n")?;
    write(&fx.outside.join("it.rs"), "outside\n")?;
    std::fs::set_permissions(
        fx.ws.join("tests/it.rs"),
        std::fs::Permissions::from_mode(0o640),
    )
    .map_err(|e| e.to_string())?;
    let target = ContainedFile::open(&fx.ws, Path::new("tests/it.rs"), false, "test stub")?;
    fx.swap_tests_for_outside_link()?;

    let current = target.read_to_string().map_err(|e| e.to_string())?;
    assert_eq!(
        current, "inside\n",
        "the read must not see the outside file"
    );
    target
        .replace(format!("{current}appended\n").as_bytes())
        .map_err(|e| e.to_string())?;
    assert_eq!(
        std::fs::read_to_string(fx.outside.join("it.rs")).map_err(|e| e.to_string())?,
        "outside\n",
        "the outside file must be untouched"
    );
    let moved = fx.ws.join("moved/it.rs");
    assert_eq!(
        std::fs::read_to_string(&moved).map_err(|e| e.to_string())?,
        "inside\nappended\n"
    );
    let mode = std::fs::metadata(&moved)
        .map_err(|e| e.to_string())?
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0o640,
        "replace keeps the existing file's mode"
    );
    let strays: Vec<_> = std::fs::read_dir(fx.ws.join("moved"))
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".ripr-atomic-")
        })
        .collect();
    assert!(strays.is_empty(), "no staging file may be left behind");
    Ok(())
}

#[test]
fn the_walk_refuses_a_link_component_even_one_that_stays_inside() -> Result<(), String> {
    let fx = Fixture::new("walk")?;
    std::os::unix::fs::symlink(fx.ws.join("tests"), fx.ws.join("alias"))
        .map_err(|e| e.to_string())?;
    let root = rustix::fs::open(
        &fx.ws,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY,
        rustix::fs::Mode::empty(),
    )
    .map_err(|e| e.to_string())?;
    let refused = super::unix::open_beneath(root, &["alias".into()], true);
    assert!(
        refused.is_err(),
        "a link met during the walk is never followed"
    );
    Ok(())
}

#[test]
fn open_walks_an_in_workspace_alias_through_its_real_directory_and_creates_parents()
-> Result<(), String> {
    let fx = Fixture::new("alias")?;
    std::os::unix::fs::symlink(fx.ws.join("tests"), fx.ws.join("alias"))
        .map_err(|e| e.to_string())?;
    let target = ContainedFile::open(&fx.ws, Path::new("alias/new/deep.rs"), true, "test stub")?;
    target.create_new(b"x").map_err(|e| e.to_string())?;
    assert!(fx.ws.join("tests/new/deep.rs").is_file());
    let again = target.create_new(b"y").map_err(|e| e.kind());
    assert_eq!(again, Err(std::io::ErrorKind::AlreadyExists));
    Ok(())
}

#[test]
fn open_refuses_a_committed_outside_link_and_a_final_link_is_not_read() -> Result<(), String> {
    let fx = Fixture::new("refuse")?;
    std::os::unix::fs::symlink(&fx.outside, fx.ws.join("out")).map_err(|e| e.to_string())?;
    let escaped = ContainedFile::open(&fx.ws, Path::new("out/a.rs"), true, "test stub");
    assert!(escaped.is_err_and(|e| e.contains("resolves outside the workspace")));

    // A link at the destination that resolves inside passes the check, but
    // it could be retargeted afterwards, so it is never read through.
    write(&fx.ws.join("tests/real.rs"), "real\n")?;
    std::os::unix::fs::symlink(fx.ws.join("tests/real.rs"), fx.ws.join("tests/link.rs"))
        .map_err(|e| e.to_string())?;
    let target = ContainedFile::open(&fx.ws, Path::new("tests/link.rs"), false, "test stub")?;
    assert!(
        target.read_to_string().is_err(),
        "a link at the destination is not followed"
    );
    Ok(())
}
