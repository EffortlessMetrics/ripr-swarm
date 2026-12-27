#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence::error_guard_pin"))]

use super::{Guard, ReturnedError, oracle_err_numeric_literal};
use crate::analysis::facts::build_index;
use crate::analysis::test_grip_evidence::FunctionSummary;
use std::fs;
use std::path::PathBuf;

#[test]
fn numeric_err_guard_reads_literal_payloads() -> Result<(), String> {
    let owner_src = "pub fn next(x: u64) -> Result<u64, u16> {
    if x == 7 {
        return Err(404);
    }
    Ok(x * 2)
}";
    let owner = owner_fn(owner_src, "next")?;
    let guards = Guard::read("x == 7", &owner);
    assert_eq!(guards.len(), 1);
    assert_eq!(guards[0].error, ReturnedError::Numeric("404".to_string()));

    let step_src = "pub fn step(n: u8) -> Result<u8, u8> {
    if n == 3 {
        return Err(9u8);
    }
    Ok(n)
}";
    let owner = owner_fn(step_src, "step")?;
    let guards = Guard::read("n == 3", &owner);
    assert_eq!(guards[0].error, ReturnedError::Numeric("9u8".to_string()));
    Ok(())
}

#[test]
fn numeric_err_oracle_matches_boundary_assertion() {
    assert_eq!(
        oracle_err_numeric_literal("assert_eq!(next(7), Err(404));").as_deref(),
        Some("404")
    );
    assert_eq!(
        oracle_err_numeric_literal("assert_eq!(step(3), Err(9u8));").as_deref(),
        Some("9u8")
    );
}

#[test]
fn equivalent_numeric_exits_do_not_fake_other_exit_differ() -> Result<(), String> {
    let owner_src = "pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Err(404u16)
}";
    let owner = owner_fn(owner_src, "check")?;
    let guards = Guard::read("n >= 30", &owner);
    assert_eq!(guards.len(), 1);
    assert!(
        !guards[0].other_exits_differ(),
        "404 and 404u16 are the same payload; the pin must not credit"
    );
    Ok(())
}

#[test]
fn equal_radix_numeric_exits_do_not_fake_other_exit_differ() -> Result<(), String> {
    let owner_src = "pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Err(0b110010100)
}";
    let owner = owner_fn(owner_src, "check")?;
    let guards = Guard::read("n >= 30", &owner);
    assert_eq!(guards.len(), 1);
    assert!(
        !guards[0].other_exits_differ(),
        "404 and 0b110010100 are the same payload; the pin must not credit"
    );
    Ok(())
}

fn owner_fn(source: &str, name: &str) -> Result<FunctionSummary, String> {
    let root = fixture_root("error-guard-pin-owner")?;
    let file = PathBuf::from("src/lib.rs");
    fs::write(root.join(&file), source).map_err(|error| error.to_string())?;
    let index = build_index(&root, std::slice::from_ref(&file))?;
    index
        .functions()
        .iter()
        .find(|function| function.name == name)
        .cloned()
        .ok_or_else(|| format!("missing owner `{name}`"))
}

fn fixture_root(label: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-21847-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    Ok(root)
}
