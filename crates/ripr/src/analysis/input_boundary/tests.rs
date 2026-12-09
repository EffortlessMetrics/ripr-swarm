#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::input_boundary"))]
use super::*;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture(label: &str) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "ripr-fanout-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
    Ok(Fixture(path))
}

#[test]
fn fanout_boundary_matches_windows_exclusion_aliases() {
    assert!(component_is_named(
        std::ffi::OsStr::new(".GIT"),
        ".git",
        true
    ));
    assert!(component_is_named(
        std::ffi::OsStr::new("TARGET"),
        "target",
        true
    ));
    assert!(!component_is_named(
        std::ffi::OsStr::new(".GIT"),
        ".git",
        false
    ));
    assert!(!component_is_named(
        std::ffi::OsStr::new("targeted"),
        "target",
        true
    ));
}

#[test]
fn fanout_boundary_observes_worker_reads_and_isolates_roots() -> Result<(), String> {
    let first = fixture("first")?;
    let second = fixture("second")?;
    let boundary = Boundary::new(&first.0)?;
    let unrelated = Boundary::new(&second.0)?;
    std::thread::scope(|scope| {
        scope
            .spawn(|| observe_module_read(&first.0, &second.0.join("external.rs"), true))
            .join()
            .map_err(|_panic| "boundary worker failed".to_string())
    })?;
    assert!(boundary.verify().is_err());
    unrelated.verify()?;
    Ok(())
}

#[test]
fn fanout_boundary_rejects_only_exclusions_below_selected_root() -> Result<(), String> {
    for excluded in [".git/private.rs", "target/generated.rs"] {
        let fixture = fixture("exclusions")?;
        std::fs::write(fixture.0.join("Cargo.toml"), "[workspace]").map_err(|e| e.to_string())?;
        let root = fixture.0.join("target/input");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        std::fs::write(root.join("Cargo.toml"), "[workspace]").map_err(|e| e.to_string())?;
        let boundary = Boundary::new(&root)?;
        observe_module_read(&root, &root.join("lib.rs"), false);
        assert!(
            boundary.verify().is_ok(),
            "outer Cargo target must not taint selected root"
        );
        observe_module_read(&root, &root.join(excluded), false);
        assert!(
            boundary.verify().is_err(),
            "{excluded} must be outside custody"
        );
    }
    Ok(())
}
#[test]
fn fanout_boundary_failure_is_scoped_to_active_root_lifecycle() -> Result<(), String> {
    let broken = fixture("broken-lifecycle")?;
    let stable = fixture("stable-lifecycle")?;
    let boundary = Boundary::new(&broken.0)?;
    let concurrent = Boundary::new(&stable.0)?;
    std::fs::remove_dir(&broken.0).map_err(|e| e.to_string())?;
    observe_module_read(&broken.0, &broken.0.join("missing.rs"), false);
    assert!(
        boundary.verify().is_err(),
        "failed observation must refuse its run"
    );
    let concurrent_result = concurrent.verify();
    drop(boundary);
    drop(concurrent);
    let fresh = Boundary::new(&stable.0)?;
    fresh.verify()?;
    concurrent_result?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn fanout_boundary_resolves_root_alias_and_absent_probes() -> Result<(), String> {
    let physical = fixture("physical")?;
    let aliases = fixture("aliases")?;
    let alias = aliases.0.join("root");
    std::os::unix::fs::symlink(&physical.0, &alias).map_err(|e| e.to_string())?;
    std::fs::write(physical.0.join("lib.rs"), "").map_err(|e| e.to_string())?;
    let boundary = Boundary::new(&alias)?;
    observe_module_read(&alias, &alias.join("lib.rs"), false);
    observe_module_read(&alias, &alias.join("absent/module.rs"), false);
    boundary.verify()?;
    observe_module_read(&alias, &alias.join(".git/absent.rs"), false);
    assert!(
        boundary.verify().is_err(),
        "alias must retain excluded-directory refusal"
    );
    Ok(())
}
#[cfg(unix)]
#[test]
fn fanout_boundary_rejects_excluded_aliases_to_captured_files() -> Result<(), String> {
    let physical = fixture("excluded-aliases")?;
    let aliases = fixture("excluded-root-alias")?;
    std::fs::write(physical.0.join("Cargo.toml"), "[workspace]").map_err(|e| e.to_string())?;
    let captured = physical.0.join("lib.rs");
    std::fs::write(&captured, "").map_err(|e| e.to_string())?;
    let alias = aliases.0.join("root");
    std::os::unix::fs::symlink(&physical.0, &alias).map_err(|e| e.to_string())?;
    for directory in [".git", "target"] {
        std::fs::create_dir(physical.0.join(directory)).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&captured, physical.0.join(directory).join("linked.rs"))
            .map_err(|e| e.to_string())?;
        for root in [&physical.0, &alias] {
            let boundary = Boundary::new(root)?;
            observe_module_read(root, &root.join("lib.rs"), false);
            boundary.verify()?;
            observe_module_read(root, &root.join(directory).join("linked.rs"), false);
            assert!(
                boundary.verify().is_err(),
                "{directory} alias must retain exclusion"
            );
        }
    }
    Ok(())
}
