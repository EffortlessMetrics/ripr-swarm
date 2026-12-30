//! Owned temporary workspace. Cargo packages actual unpublished fixture crates.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Fixture {
    pub(crate) root: PathBuf,
    pub(crate) source: PathBuf,
    pub(crate) stage: PathBuf,
    pub(crate) packages: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    pub(crate) fn new() -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join("target")
            .join(format!(
                "retained-publication-{}-{stamp}-{}",
                std::process::id(),
                NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let fixture = Self {
            source: root.join("source"),
            stage: root.join("stage"),
            packages: root.join("retained"),
            root,
        };
        let files = [
            (
                "Cargo.toml",
                "[workspace]\nmembers=['apps/*','parts/wire','internal/dev']\nresolver='2'\n[workspace.package]\nversion='0.7.3'\nedition='2024'\nlicense='MIT'\n",
            ),
            (".gitignore", "/target/\n"),
            (
                "parts/wire/Cargo.toml",
                "[package]\nname='protocol-wire'\nversion.workspace=true\nedition.workspace=true\nlicense.workspace=true\ndescription='retained fixture support'\n[features]\ntest-fixtures=[]\n",
            ),
            ("parts/wire/src/lib.rs", "pub fn recorded() -> u8 { 7 }\n"),
            (
                "apps/demo/Cargo.toml",
                "[package]\nname='release-demo'\nversion.workspace=true\nedition.workspace=true\nlicense.workspace=true\ndescription='retained fixture facade'\nreadme='README.md'\n[dependencies]\nwire_api={package='protocol-wire',path='../../parts/wire',version='=0.7.3',default-features=false}\n[dev-dependencies]\nwire_api={package='protocol-wire',path='../../parts/wire',version='=0.7.3',features=['test-fixtures']}\n",
            ),
            (
                "apps/demo/src/main.rs",
                "fn main() { println!(\"{}\", wire_api::recorded()); }\n",
            ),
            ("apps/demo/README.md", "Retained fixture public bytes.\n"),
            (
                "internal/dev/Cargo.toml",
                "[package]\nname='private-dev'\nversion='0.1.0'\nedition='2024'\npublish=false\n",
            ),
            ("internal/dev/src/lib.rs", "pub fn private() {}\n"),
        ];
        for (path, text) in files {
            let path = fixture.source.join(path);
            std::fs::create_dir_all(path.parent().ok_or("fixture file has no parent")?)
                .map_err(|error| error.to_string())?;
            std::fs::write(path, text).map_err(|error| error.to_string())?;
        }
        git_bytes(&fixture.source, &["init", "-q"])?;
        git_bytes(&fixture.source, &["config", "core.autocrlf", "false"])?;
        let args = ["generate-lockfile", "--offline"].map(str::to_string);
        command("cargo", &args, &fixture.source, MANIFEST_BYTES, &[])?;
        git_bytes(&fixture.source, &["add", "-A"])?;
        git_bytes(
            &fixture.source,
            &[
                "-c",
                "user.name=retained-fixture",
                "-c",
                "user.email=retained-fixture@example.invalid",
                "commit",
                "-q",
                "--no-gpg-sign",
                "-m",
                "source",
            ],
        )?;
        git_bytes(
            &fixture.root,
            &[
                "-c",
                "core.autocrlf=false",
                "clone",
                "--quiet",
                "--shared",
                fixture.source.to_str().ok_or("source UTF-8")?,
                fixture.stage.to_str().ok_or("stage UTF-8")?,
            ],
        )?;
        // `-c` before `clone` configures that one process only. The stage's own later
        // `reset --hard` must keep committed bytes as well: under a host
        // `core.autocrlf=true` (Git for Windows' default) it would rewrite every
        // changed manifest with CRLF (#17052).
        git_bytes(&fixture.stage, &["config", "core.autocrlf", "false"])?;
        let args = [
            "package",
            "--target-dir",
            "target",
            "--offline",
            "--locked",
            "--no-verify",
            "-p",
            "protocol-wire",
            "-p",
            "release-demo",
        ]
        .map(str::to_string);
        command("cargo", &args, &fixture.stage, 4 * MANIFEST_BYTES, &[])?;
        std::fs::create_dir(&fixture.packages).map_err(|error| error.to_string())?;
        for name in ["protocol-wire", "release-demo"] {
            let filename = format!("{name}-0.7.3.crate");
            std::fs::copy(
                fixture.stage.join("target/package").join(&filename),
                fixture.packages.join(filename),
            )
            .map_err(|error| error.to_string())?;
        }
        Ok(fixture)
    }
}
