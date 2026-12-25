#![cfg(not(ripr_lib_test_skip = "process_owner"))]
use super::{ProgramResolution, absolute_path_entries, resolve_program_outside_root_in};
use std::path::{Path, PathBuf};

fn scratch(label: &str) -> Result<PathBuf, String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-program-path-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    Ok(dir)
}

fn executable(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let file = dir.join(name);
    std::fs::write(&file, "#!/bin/sh\n").map_err(|e| format!("write: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod: {e}"))?;
    }
    Ok(file)
}

fn resolve(
    path: &std::ffi::OsStr,
    root: &Path,
    opt_in: bool,
) -> Result<PathBuf, ProgramResolution> {
    resolve_program_outside_root_in("ripr-probe-tool", path, None, root, opt_in)
}

#[test]
fn a_path_hit_inside_the_root_is_refused_and_one_outside_runs() -> Result<(), String> {
    let root = scratch("root")?;
    let outside = scratch("outside")?;
    executable(&root, "ripr-probe-tool")?;
    let outside_tool = executable(&outside, "ripr-probe-tool")?;
    let canonical_root = std::fs::canonicalize(&root).map_err(|e| e.to_string())?;

    // A PATH entry naming the checkout itself: refused, with the judged path.
    assert_eq!(
        resolve(root.as_os_str(), &root, false),
        Err(ProgramResolution::InsideRoot(
            canonical_root.join("ripr-probe-tool")
        ))
    );
    // The user's explicit opt-in admits it.
    assert_eq!(
        resolve(root.as_os_str(), &root, true),
        Ok(canonical_root.join("ripr-probe-tool"))
    );
    // A hit outside the checkout resolves to its absolute real path.
    assert_eq!(
        resolve(outside.as_os_str(), &root, false),
        Ok(std::fs::canonicalize(&outside_tool).map_err(|e| e.to_string())?)
    );
    // Empty and `.` entries are cwd aliases and are never searched, so a
    // committed tool is not found through them even with the opt-in.
    let cwd_aliases =
        std::env::join_paths([Path::new(""), Path::new(".")]).map_err(|e| e.to_string())?;
    assert_eq!(
        resolve(&cwd_aliases, &root, true),
        Err(ProgramResolution::NotFound)
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_path_entry_linked_into_the_root_is_judged_by_its_real_location() -> Result<(), String> {
    let root = scratch("linked-root")?;
    let links = scratch("links")?;
    executable(&root, "ripr-probe-tool")?;
    let link = links.join("bin");
    std::os::unix::fs::symlink(&root, &link).map_err(|e| format!("symlink: {e}"))?;
    let canonical_root = std::fs::canonicalize(&root).map_err(|e| e.to_string())?;
    assert_eq!(
        resolve(link.as_os_str(), &root, false),
        Err(ProgramResolution::InsideRoot(
            canonical_root.join("ripr-probe-tool")
        ))
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&links);
    Ok(())
}

#[test]
fn only_absolute_path_entries_reach_a_child_when_one_is_relative() -> Result<(), String> {
    let first = std::env::temp_dir().join("ripr-first-bin");
    let second = std::env::temp_dir().join("ripr-second-bin");
    let join = |entries: &[&Path]| std::env::join_paths(entries).map_err(|e| e.to_string());
    let absolute = join(&[&first, &second])?;
    // An ordinary PATH is left alone.
    assert_eq!(absolute_path_entries(&absolute), None);
    for relative in ["", ".", "node_modules/.bin"] {
        let relative = Path::new(relative);
        for entries in [
            [relative, first.as_path(), second.as_path()],
            [first.as_path(), relative, second.as_path()],
            [first.as_path(), second.as_path(), relative],
        ] {
            assert_eq!(
                absolute_path_entries(&join(&entries)?),
                Some(absolute.clone()),
                "{entries:?}"
            );
        }
    }
    // Nothing absolute is left: the child must not search its own directory.
    assert_eq!(
        absolute_path_entries(&join(&[Path::new("."), Path::new("bin")])?),
        Some(std::ffi::OsString::from("/"))
    );
    // A PATH that is set but empty is that same directory, not the default.
    assert_eq!(
        absolute_path_entries(std::ffi::OsStr::new("")),
        Some(std::ffi::OsString::from("/"))
    );
    Ok(())
}
