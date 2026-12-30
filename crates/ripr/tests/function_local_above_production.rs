//! #21498: a test that binds a function to a local reads like the direct
//! call, but only where that moves no production function in the text. A seam
//! id and `ripr agent stub` go by the byte place of the function they name.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-function-local-above-production-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The stub document of `first`, which `src/lib.rs` declares on `line`.
fn stub_of_first(lib: &str, line: usize) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let write = |name: &str, text: &str| {
        std::fs::write(scratch.0.join(name), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    let at = format!("src/lib.rs:{line}");
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&scratch.0)
        .args(["agent", "stub", "--root", ".", "--at", &at, "--json"])
        .output()
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{error}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

const FIRST: &str = "pub fn first(n: i32) -> i32 {\n    n + 41\n}\n";
const THROUGH_LOCAL: &str =
    "let a_rather_long_alias = helper;\n        assert_eq!(a_rather_long_alias(2), 2);";

fn module(body: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    use super::*;\n    fn helper(n: i32) -> i32 {{ n }}\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    )
}

#[test]
fn a_function_below_the_test_module_keeps_its_stub_and_its_seam_id() -> Result<(), String> {
    // The direct call, padded so that both files put `first` at one place.
    let direct = "assert_eq!(helper(2), 2);\n        //";
    let padding = "-".repeat(THROUGH_LOCAL.len() - direct.len());
    let direct = format!("{direct}{padding}");
    let mut seams = Vec::new();
    for body in [THROUGH_LOCAL, direct.as_str()] {
        let stub = stub_of_first(&format!("{}{FIRST}", module(body)), 12)?;
        assert_eq!(stub["state"], "ready", "{body}: {stub}");
        assert_eq!(stub["owner"], "src/lib.rs::first", "{body}: {stub}");
        seams.push(stub["seam_id"].clone());
    }
    assert!(seams[0].is_string());
    assert_eq!(seams[0], seams[1]);
    Ok(())
}

#[test]
fn a_test_module_at_the_end_still_reads_the_local() -> Result<(), String> {
    let grip = |test: &str| -> Result<Value, String> {
        let tests = module(test);
        Ok(stub_of_first(&format!("{FIRST}{tests}"), 2)?["grip_class"].clone())
    };
    let direct = grip("assert_eq!(first(2), 43);")?;
    assert_eq!(
        grip("let f = first;\n        assert_eq!(f(2), 43);")?,
        direct
    );
    assert_ne!(grip("assert_eq!(helper(2), 2);")?, direct);
    Ok(())
}
