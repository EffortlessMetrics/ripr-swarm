//! What cargo built, by content. A result belongs to the bytes that produced
//! it: an executable with other bytes must run again, and a variant that
//! leaves every product byte-identical was never compiled in.

use crate::libtest::{self, TestResult};
use crate::proc;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Product {
    /// Package, target kind and target name; stable across variants.
    pub label: String,
    pub path: PathBuf,
    pub sha256: String,
    pub is_test: bool,
    pub harness_dir: PathBuf,
}

impl Product {
    /// Beside the original, since tests look for other programs from where
    /// they are.
    pub fn head_copy(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".head");
        PathBuf::from(name)
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    std::fs::read(path)
        .map(|bytes| sha256(&bytes))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Every program and dynamic library of the workspace members in one
/// `cargo --message-format=json` stream. Static libraries are left out: rustc
/// does not write them byte-reproducibly, and the programs that link them are
/// what runs.
pub fn from_messages(stream: &str, root: &Path) -> Result<Vec<Product>, String> {
    let mut products = Vec::new();
    for line in stream.lines().filter(|line| line.starts_with('{')) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let manifest = Path::new(message["manifest_path"].as_str().unwrap_or_default());
        if !manifest.starts_with(root) {
            continue;
        }
        let kind = message["target"]["kind"][0].as_str().unwrap_or("?");
        if kind == "custom-build" {
            continue;
        }
        let is_test = message["profile"]["test"] == true;
        let executable = message["executable"].as_str();
        let files: Vec<&str> = match executable {
            Some(path) => vec![path],
            None => message["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|path| {
                    let extension = Path::new(path).extension();
                    extension.is_some_and(|e| e == "so" || e == "dylib" || e == "dll")
                })
                .collect(),
        };
        let dir = manifest.parent().unwrap_or(root).to_path_buf();
        for path in files {
            let package = dir.strip_prefix(root).unwrap_or(&dir).display();
            let name = message["target"]["name"].as_str().unwrap_or("?");
            let form = if is_test { "test" } else { "build" };
            products.push(Product {
                label: format!("{package}:{kind}:{name}:{form}"),
                sha256: sha256_file(Path::new(path))?,
                path: PathBuf::from(path),
                is_test: is_test && executable.is_some(),
                harness_dir: dir.clone(),
            });
        }
    }
    // Unit tests first: they are the cheapest place to notice a change.
    products.sort_by_key(|p| (!is_library_test(&p.label), p.label.clone()));
    products.dedup_by(|a, b| a.label == b.label && a.path == b.path);
    Ok(products)
}

pub fn digests(products: &[Product]) -> BTreeMap<String, String> {
    products
        .iter()
        .map(|p| (p.label.clone(), p.sha256.clone()))
        .collect()
}

pub struct Runner<'a> {
    pub library_path: String,
    pub scratch: &'a Path,
    pub memory_gb: u64,
}

impl Runner<'_> {
    fn command(&self, product: &Product) -> Command {
        // The shell only sets the limit; `exec` leaves the test in its place.
        let mut command = Command::new("sh");
        let limit = match self.memory_gb {
            0 => String::new(),
            gb => format!("ulimit -v {}; ", gb * 1024 * 1024),
        };
        command.args(["-c", &format!("{limit}exec \"$0\" \"$@\"")]);
        command.arg(&product.path);
        command
            .current_dir(&product.harness_dir)
            .env("CARGO_MANIFEST_DIR", &product.harness_dir)
            .env("LD_LIBRARY_PATH", &self.library_path);
        command
    }

    /// Names this executable would run by default. `None`: it does not speak
    /// the libtest protocol and can only pass or fail as a whole.
    pub fn list(&self, product: &Product, limit: Duration) -> Result<Option<Vec<String>>, String> {
        let list = |extra: &[&str]| {
            let mut command = self.command(product);
            command.args(["--list", "--format", "terse"]).args(extra);
            proc::run(&mut command, self.scratch, limit)
        };
        let all = list(&[])?;
        let ignored = list(&["--ignored"])?;
        if !all.success() || !ignored.success() {
            return Ok(None);
        }
        let names = libtest::parse_list(&all.stdout);
        if names.is_empty() && !all.stdout.contains(": benchmark") {
            // A program that ignores its arguments may print nothing at all.
            // Only libtest says that it ran nothing.
            let run = self.run(product, None, limit, None)?;
            if !all.stdout.trim().is_empty() || !run.stdout.contains("running 0 tests") {
                return Ok(None);
            }
        }
        let ignored: BTreeSet<String> = libtest::parse_list(&ignored.stdout).into_iter().collect();
        Ok(Some(
            names.into_iter().filter(|n| !ignored.contains(n)).collect(),
        ))
    }

    pub fn run(
        &self,
        product: &Product,
        only: Option<&str>,
        limit: Duration,
        env: Option<(&str, &Path)>,
    ) -> Result<proc::Finished, String> {
        let mut command = self.command(product);
        if let Some(name) = only {
            command.args(["--exact", name]);
        }
        if let Some((key, value)) = env {
            command.env(key, value);
        }
        proc::run(&mut command, self.scratch, limit)
    }
}

/// Whether a label is `package:kind:name:form` for the unit tests of a library
/// of any kind. A package or program may have "lib" in its name.
pub fn is_library_test(label: &str) -> bool {
    let mut parts = label.rsplit(':');
    let (form, _, kind) = (parts.next(), parts.next(), parts.next());
    form == Some("test") && kind.is_some_and(|kind| kind.ends_with("lib"))
}

/// Name used for an executable without libtest results.
pub const WHOLE: &str = "<whole executable>";

pub fn results_of(run: &proc::Finished, listed: bool) -> BTreeMap<String, TestResult> {
    if listed {
        return libtest::parse_results(&run.stdout);
    }
    if run.cut_short() {
        return BTreeMap::new();
    }
    let result = if run.success() {
        TestResult::Passed
    } else {
        TestResult::Failed
    };
    BTreeMap::from([(WHOLE.to_string(), result)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_is_known_by_its_kind() {
        assert!(is_library_test("a:lib:a:test") && is_library_test("a:rlib:a:test"));
        assert!(!is_library_test("a/foolib:bin:foolib:test"));
        assert!(!is_library_test("a:lib:a:build"));
    }

    #[test]
    fn keeps_workspace_products_and_binds_them_to_their_bytes() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("rust-truth-product-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let exe = dir.join("exe");
        std::fs::write(&exe, b"one").map_err(|e| e.to_string())?;
        let line = |manifest: &Path| {
            serde_json::json!({
                "reason": "compiler-artifact", "manifest_path": manifest,
                "target": {"kind": ["lib"], "name": "a"}, "profile": {"test": true},
                "executable": exe, "filenames": [exe],
            })
        };
        let stream = format!(
            "{}\n{}\n",
            line(&dir.join("Cargo.toml")),
            line(Path::new("/registry/dep/Cargo.toml"))
        );
        let before = from_messages(&stream, &dir)?;
        assert_eq!(before.len(), 1);
        assert!(before[0].is_test);
        std::fs::write(&exe, b"two").map_err(|e| e.to_string())?;
        assert_ne!(digests(&before), digests(&from_messages(&stream, &dir)?));
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
    }
}
