//! Exercise the actual provenance producer with only the linked contract dirty.

use super::{run_command, run_command_with_env, run_git};
use std::fs;
use std::path::Path;

#[test]
fn contract_edit_invalidates_the_build_identity() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let facade = root.join("crates/ripr");
    let contract = root.join("crates/ripr-contract");
    for dir in [&facade, &contract] {
        fs::create_dir_all(dir.join("src"))?;
        fs::write(dir.join("Cargo.toml"), "")?;
    }
    fs::create_dir(facade.join("vendor"))?;
    fs::write(facade.join("build.rs"), "")?;
    fs::write(root.join("Cargo.lock"), "")?;
    let input = contract.join("src/lib.rs");
    fs::write(&input, "pub const VALUE: u8 = 1;")?;
    run_git(root, &["init"])?;
    run_git(root, &["add", "."])?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            "fixture",
        ],
    )?;

    let binary = root.join(format!("build-script{}", std::env::consts::EXE_SUFFIX));
    let producer = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    let compiler = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let compiled = run_command(
        &compiler,
        Some(root),
        &[
            "--edition=2024",
            producer.to_str().ok_or("producer path")?,
            "-o",
            binary.to_str().ok_or("binary path")?,
        ],
    )?;
    assert!(compiled.status.success(), "{compiled:?}");
    let run = |profile| -> Result<String, Box<dyn std::error::Error>> {
        let output = run_command_with_env(
            binary.to_str().ok_or("binary path")?,
            &facade,
            &[],
            &[
                ("PROFILE", profile),
                ("CARGO_MANIFEST_DIR", facade.to_str().ok_or("fixture path")?),
            ],
        )?;
        assert!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    };
    assert!(
        run("release")?
            .lines()
            .any(|line| line == "cargo:rustc-env=RIPR_BUILD_COMMIT_DIRTY=false")
    );
    fs::write(&input, "pub const VALUE: u8 = 2;")?;
    let dev = run("debug")?;
    assert!(
        dev.lines()
            .any(|line| line == "cargo:rustc-env=RIPR_BUILD_COMMIT_DIRTY=true")
    );
    assert!(
        dev.lines()
            .any(|line| line == "cargo:rustc-env=RIPR_BUILD_SOURCE_DIGEST=")
    );
    let contract_src = fs::canonicalize(contract.join("src"))?;
    let watches_contract = dev
        .lines()
        .filter_map(|line| line.strip_prefix("cargo:rerun-if-changed="))
        .filter_map(|path| fs::canonicalize(facade.join(path)).ok())
        .any(|path| path == contract_src);
    assert!(watches_contract, "{dev}");
    let digest = |output: String| -> Result<String, Box<dyn std::error::Error>> {
        Ok(output
            .lines()
            .find_map(|line| line.strip_prefix("cargo:rustc-env=RIPR_BUILD_SOURCE_DIGEST="))
            .filter(|value| !value.is_empty())
            .ok_or("missing release source digest")?
            .to_owned())
    };
    let first = digest(run("release")?)?;
    assert_eq!(first, digest(run("release")?)?);
    fs::write(&input, "pub const VALUE: u8 = 3;")?;
    assert_ne!(first, digest(run("release")?)?);
    Ok(())
}
