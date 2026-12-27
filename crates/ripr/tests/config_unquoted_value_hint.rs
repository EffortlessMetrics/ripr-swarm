//! A text value written without quotes gets a next step (#20604).
//! `mode = fast` used to print only the TOML parser's guess at the bare word
//! (`invalid boolean, expected `false``), which does not say what to write.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const HINT: &str = "write a text value in double quotes, for example `\"value\"`; only `true`, `false` (lowercase) and numbers go without quotes";

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

/// Exit code and stderr of `command` in a scratch dir holding `config` as
/// its `ripr.toml`.
fn run(config: &str, command: &[&str]) -> Result<(Option<i32>, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-unquoted-value-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(dir.clone());
    std::fs::create_dir_all(&dir).map_err(|error| format!("create dir: {error}"))?;
    std::fs::write(dir.join("ripr.toml"), config).map_err(|error| format!("write: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&dir)
        .args(command)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[test]
fn an_unquoted_text_value_is_refused_with_how_to_write_it() -> Result<(), String> {
    for config in [
        "[analysis]\nmode = fast\n",
        "[analysis]\nmode = instant\n",
        "[analysis]\nbase_ref = origin/main\n",
        "[languages]\nenabled = [rust]\n",
        "[languages]\nenabled = [\"rust\", python]\n",
        "[lsp]\nseam_diagnostics = yes\n",
        "[lsp]\nseam_diagnostics = True\n",
        "[suppressions]\npath = .ripr/s.toml\n",
    ] {
        let (code, stderr) = run(config, &["config", "validate", "--root", "."])?;
        assert_ne!(code, Some(0), "{config:?} must be refused; stderr {stderr}");
        assert_eq!(
            stderr.matches(HINT).count(),
            1,
            "{config:?} must print the hint once; stderr {stderr}"
        );
        // The hint sits directly under the parser's reason.
        assert!(
            !stderr.contains(&format!("\n\n{HINT}")),
            "no blank line before the hint; stderr {stderr}"
        );
    }
    Ok(())
}

#[test]
fn check_prints_the_same_hint() -> Result<(), String> {
    let (code, stderr) = run("[analysis]\nmode = fast\n", &["check", "--root", "."])?;
    assert_ne!(code, Some(0), "stderr {stderr}");
    assert!(stderr.contains(HINT), "stderr {stderr}");
    Ok(())
}

#[test]
fn other_syntax_errors_and_valid_files_do_not_get_it() -> Result<(), String> {
    for config in [
        "[analysis]\nmode = \"fast\n",
        "[analysis]\nmode fast\n",
        "[analysis\nmode = \"fast\"\n",
        "[analysis]\nmode = 1x\n",
        "[analysis]\nmode = \"warp\"\n",
        "[analysis]\nmode = true\n",
    ] {
        let (code, stderr) = run(config, &["config", "validate", "--root", "."])?;
        assert_ne!(
            code,
            Some(0),
            "{config:?} is still an error; stderr {stderr}"
        );
        assert!(
            !stderr.contains(HINT),
            "{config:?} must not print the quoting hint; stderr {stderr}"
        );
    }
    let (code, stderr) = run(
        "[analysis]\nmode = \"fast\"\n",
        &["config", "validate", "--root", "."],
    )?;
    assert_eq!(code, Some(0), "stderr {stderr}");
    assert!(!stderr.contains(HINT), "stderr {stderr}");
    Ok(())
}
