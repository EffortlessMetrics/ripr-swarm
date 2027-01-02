//! #21836: `ripr continue` repeats the test command `ripr repair` printed. The
//! packet's bare `cargo test NAME`, run from the repository root, reaches no
//! test of a member crate and exits 0, or finds no manifest at all.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const LIB_OLD: &str = "pub fn shipping(total: u32) -> u32 {\n    if total > 100 {\n        total - 10\n    } else {\n        total\n    }\n}\n";

const WEAK_TEST: &str =
    "use shop::shipping;\n\n#[test]\nfn big_orders() {\n    assert_eq!(shipping(200), 190);\n}\n";

const BOUNDARY_TEST: &str =
    "\n#[test]\nfn shipping_boundary_test() {\n    assert_eq!(shipping(100), 90);\n}\n";

struct Repo {
    root: PathBuf,
    /// The crate's directory below the root, with a trailing `/`, or empty.
    krate: &'static str,
}

impl Repo {
    /// A `shop` crate at `krate` with the boundary change committed on
    /// `feature`, and `root_manifest` as the root `Cargo.toml` if given.
    fn create(krate: &'static str, root_manifest: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-rust-finish-command-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root, krate };
        repo.write(".gitignore", "target/\n")?;
        if let Some(manifest) = root_manifest {
            repo.write("Cargo.toml", manifest)?;
            repo.write("src/lib.rs", "")?;
        }
        repo.write(
            &format!("{krate}Cargo.toml"),
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        repo.write(&format!("{krate}src/lib.rs"), LIB_OLD)?;
        repo.write(&format!("{krate}tests/shipping.rs"), WEAK_TEST)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-qb", "feature"])?;
        repo.write(
            &format!("{krate}src/lib.rs"),
            &LIB_OLD.replace("total > 100", "total >= 100"),
        )?;
        repo.git(&["commit", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn append(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(name);
        let mut source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        source.push_str(text);
        std::fs::write(path, source).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Runs `ripr` in the root and returns what it printed; it must succeed.
    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        let screen = text(&output);
        if output.status.success() {
            Ok(screen)
        } else {
            Err(format!("ripr {args:?} must succeed:\n{screen}"))
        }
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The command after `label` on the one line of `screen` that has it.
fn command_after<'a>(screen: &'a str, label: &str) -> Result<&'a str, String> {
    screen
        .lines()
        .find(|line| line.trim_start().starts_with(label))
        .and_then(|line| line.find("cargo test").map(|at| &line[at..]))
        .ok_or_else(|| format!("no `{label}` command in:\n{screen}"))
}

#[test]
fn continue_repeats_the_command_the_repair_start_printed() -> Result<(), String> {
    let workspace = "[package]\nname = \"root\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"crates/shop\"]\n";
    for (case, krate, root_manifest) in [
        ("a member crate", "crates/shop/", Some(workspace)),
        (
            "a crate below a root without a manifest",
            "services/shop/",
            None,
        ),
        ("a crate at the root", "", None),
    ] {
        let repo = Repo::create(krate, root_manifest)?;
        let started = repo.ripr(&["repair", "--root", "."])?;
        let start = command_after(&started, "Run the new test:")?.to_string();
        assert_eq!(
            start,
            format!(
                "cargo test --manifest-path {krate}Cargo.toml --test shipping shipping_boundary_test"
            ),
            "{case}"
        );
        repo.append(&format!("{}tests/shipping.rs", repo.krate), BOUNDARY_TEST)?;
        let finished = repo.ripr(&["continue", "--root", "."])?;
        assert_eq!(
            command_after(&finished, "test command from the repair start")?,
            start,
            "{case}:\n{finished}"
        );
    }
    Ok(())
}
