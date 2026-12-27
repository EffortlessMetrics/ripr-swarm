//! Exercise the public dispatch boundary with the built binary in another workspace.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn invoke(cwd: &Path, gate: &str) -> Result<std::process::Output, String> {
    xtask_bin::output(|command| {
        command.current_dir(cwd).arg(gate);
    })
}

const UNFORMATTED: &str = "pub fn gate_probe( ) { }\n";
const UNSORTED: &str = "zeta\nalpha\n";

fn assert_gates_refused(
    root: &Path,
    cwd: &Path,
    expected: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    for gate in [
        "check-fast",
        "ci-fast",
        "precommit",
        "shape",
        "fix-pr",
        "check-pr",
        "ci-full",
    ] {
        let output = invoke(cwd, gate)?;
        let stderr = String::from_utf8(output.stderr)?;
        assert_eq!(output.status.code(), Some(1), "{gate}: {stderr}");
        assert!(stderr.contains(expected), "{gate}: {stderr}");
        assert!(output.stdout.is_empty(), "{gate} emitted gate output");
        assert!(
            !stderr.lines().any(|line| line.starts_with("$ ")),
            "{gate} started a gate command: {stderr}"
        );
        for dir in [cwd, root] {
            for artifact in ["target/ripr/reports", "target/tmp/check-pr"] {
                assert!(
                    !dir.join(artifact).exists(),
                    "{gate} created {artifact} in {dir:?}"
                );
            }
            assert_eq!(
                fs::read_to_string(dir.join("policy/probe.txt"))?,
                UNSORTED,
                "{gate}"
            );
        }
        for member in ["xtask", "crates/ripr"] {
            assert_eq!(
                fs::read_to_string(root.join(member).join("src/lib.rs"))?,
                UNFORMATTED,
                "{gate}"
            );
        }
    }
    Ok(())
}

#[test]
fn public_gates_refuse_nested_calls_before_touching_the_workspace()
-> Result<(), Box<dyn std::error::Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-gates-{}-{nonce}", std::process::id()));
    fs::create_dir_all(std::env::temp_dir())?;
    fs::create_dir(&root)?;
    let fixture = Fixture(root.canonicalize()?);
    let root = fixture.0.as_path();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/ripr\", \"xtask\"]\nresolver = \"2\"\n",
    )?;
    for (dir, name) in [("crates/ripr", "ripr"), ("xtask", "xtask")] {
        let member = root.join(dir);
        fs::create_dir_all(member.join("src"))?;
        fs::write(
            member.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )?;
        fs::write(member.join("src/lib.rs"), UNFORMATTED)?;
    }
    for subdir in ["", "xtask", "docs"] {
        let dir = root.join(subdir);
        fs::create_dir_all(dir.join("policy"))?;
        fs::write(dir.join("policy/probe.txt"), UNSORTED)?;
    }
    for subdir in ["xtask", "docs"] {
        let cwd = root.join(subdir);
        let expected = format!(
            "run from the RIPR workspace root {} (current directory: {})",
            root.display(),
            cwd.display()
        );
        assert_gates_refused(root, &cwd, &expected)?;
    }

    // A foreign Cargo workspace with the same directory layout is not RIPR.
    let manifest = root.join("crates/ripr/Cargo.toml");
    let original = fs::read(&manifest)?;
    fs::write(
        &manifest,
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    assert_gates_refused(
        root,
        root,
        "is not the RIPR workspace: missing workspace member ripr at crates/ripr/Cargo.toml",
    )?;
    fs::write(manifest, original)?;

    // Each public route must still reach the formatter at a valid root. Stop
    // before compilation or PR summary generation even outside a Git checkout.
    for gate in ["ci-fast", "check-pr", "ci-full"] {
        let output = invoke(root, gate)?;
        assert_eq!(output.status.code(), Some(1), "{gate}");
        assert!(
            String::from_utf8(output.stdout)?.contains("gate_probe"),
            "{gate}"
        );
    }
    fs::write(
        root.join("xtask/src/lib.rs"),
        "pub fn invalid_gate_probe(\n",
    )?;
    let output = invoke(root, "fix-pr")?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr)?.contains("invalid_gate_probe"));
    Ok(())
}

#[test]
fn bump_version_leaves_a_resolvable_locked_pair() -> Result<(), Box<dyn std::error::Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let fixture =
        Fixture(std::env::temp_dir().join(format!("ripr-bump-{}-{nonce}", std::process::id())));
    let root = &fixture.0;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("missing workspace")?;
    let paths = [
        "Cargo.toml",
        "Cargo.lock",
        "crates/ripr/Cargo.toml",
        "editors/vscode/package.json",
        "editors/vscode/package-lock.json",
        "editors/vscode/distribution.json",
        "packaging/npm/launcher/package.json",
    ];
    for path in [
        "policy/distribution.toml",
        "editors/vscode/package.json",
        "editors/vscode/package-lock.json",
        "editors/vscode/distribution.json",
        "packaging/npm/launcher/package.json",
    ] {
        let destination = root.join(path);
        fs::create_dir_all(destination.parent().ok_or("missing parent")?)?;
        fs::copy(source.join(path), destination)?;
    }
    let launcher: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("packaging/npm/launcher/package.json"))?)?;
    let old = launcher["version"]
        .as_str()
        .ok_or("missing launcher version")?;
    let new = "19.2.10-rc.1";
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nmembers = ['crates/*']\nresolver = '2'\n[workspace.package]\nversion = '{old}'\n"
        ),
    )?;
    let package = |name: &str| {
        format!("[package]\nname = '{name}'\nversion.workspace = true\nedition = '2024'\n")
    };
    for name in ["ripr", "ripr-contract"] {
        let member = root.join("crates").join(name);
        fs::create_dir_all(member.join("src"))?;
        fs::write(member.join("src/lib.rs"), "")?;
        fs::write(member.join("Cargo.toml"), package(name))?;
    }
    let product_path = root.join("crates/ripr/Cargo.toml");
    let product = format!(
        "{}\n[dev-dependencies.ripr-contract]\npath = '../ripr-contract'\nversion = '={old}'\n[dependencies]\nripr-contract = {{ version = '={old}', path = '../ripr-contract' }}\n[package.metadata]\nexample = '={old}'\n",
        package("ripr")
    );
    fs::write(&product_path, &product)?;
    let metadata = |locked: bool| {
        let mut command = std::process::Command::new("cargo");
        command
            .current_dir(root)
            .args(["metadata", "--format-version", "1", "--offline"]);
        if locked {
            command.arg("--locked");
        }
        command.output()
    };
    let initial = metadata(false)?;
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stderr)
    );

    let bump = || {
        xtask_bin::output(|command| {
            command.current_dir(root).args(["bump-version", new]);
        })
    };
    // A drifted dev pin must be diagnosed before changing even the normal pin.
    fs::write(
        &product_path,
        product.replacen(&format!("'={old}'"), "'=9.0.0'", 1),
    )?;
    let snapshot = || {
        paths
            .iter()
            .map(|path| fs::read(root.join(path)))
            .collect::<Result<Vec<_>, _>>()
    };
    let before = snapshot()?;
    let refused = bump()?;
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("dev-dependencies"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert_eq!(snapshot()?, before);

    // Failure in Cargo resolution happens after the manifests have been written.
    fs::write(
        &product_path,
        product.replace("../ripr-contract", "../missing-contract"),
    )?;
    let before = snapshot()?;
    let refused = bump()?;
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("missing-contract"));
    assert_eq!(snapshot()?, before);

    fs::write(&product_path, &product)?;
    let updated = bump()?;
    assert!(
        updated.status.success(),
        "{}",
        String::from_utf8_lossy(&updated.stderr)
    );
    let resolved = metadata(true)?;
    assert!(
        resolved.status.success(),
        "{}",
        String::from_utf8_lossy(&resolved.stderr)
    );
    let graph: serde_json::Value = serde_json::from_slice(&resolved.stdout)?;
    let packages = graph["packages"].as_array().ok_or("missing packages")?;
    assert_eq!(packages.len(), 2);
    for package in packages {
        assert_eq!(package["version"], new);
    }
    let cli = packages
        .iter()
        .find(|package| package["name"] == "ripr")
        .ok_or("missing ripr")?;
    let dependencies = cli["dependencies"]
        .as_array()
        .ok_or("missing dependencies")?;
    assert_eq!(dependencies.len(), 2);
    for dependency in dependencies {
        assert_eq!(dependency["name"], "ripr-contract");
        assert_eq!(dependency["req"], format!("={new}"));
    }
    assert_eq!(cli["metadata"]["example"], format!("={old}"));

    // Keep the existing release transaction's JSON surfaces covered as well.
    let read_json = |path: &str| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(&fs::read(root.join(path))?)?)
    };
    assert_eq!(read_json("editors/vscode/package.json")?["version"], new);
    let lock = read_json("editors/vscode/package-lock.json")?;
    assert_eq!(lock["version"], new);
    assert_eq!(lock["packages"][""]["version"], new);
    let launcher = read_json("packaging/npm/launcher/package.json")?;
    assert_eq!(launcher["version"], new);
    assert_eq!(launcher["publishConfig"]["tag"], "next");
    assert_eq!(launcher["publishConfig"]["access"], "public");
    assert_eq!(launcher["engines"]["node"], ">=20");
    let native = launcher["optionalDependencies"]
        .as_object()
        .ok_or("missing native packages")?;
    assert_eq!(native.len(), 5);
    for version in native.values() {
        assert_eq!(version, new);
    }
    Ok(())
}
