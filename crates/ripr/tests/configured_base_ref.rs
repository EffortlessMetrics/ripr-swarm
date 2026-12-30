//! #17771: `[analysis] base_ref` names the comparison base once for a
//! repository whose trunk is not `main`/`master`. Precedence is explicit
//! `--base`/`--diff`, then the configured key, then automatic resolution. A
//! configured ref that does not resolve is refused with the key named, never
//! replaced by the automatic search.

#[path = "common/fixture_temp.rs"]
mod fixture_temp;

use fixture_temp::fixture_temp_dir;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const BASE_LIB: &str = "pub fn limit(n: u32) -> u32 {\n    if n > 10 {\n        10\n    } else {\n        n\n    }\n}\n";
const NEW_LIB: &str = "pub fn limit(n: u32) -> u32 {\n    if n >= 10 {\n        10\n    } else {\n        n\n    }\n}\n";
const TEST: &str = "use fx::limit;\n\n#[test]\nfn caps() {\n    assert_eq!(limit(50), 10);\n}\n";

struct Repo(PathBuf);

impl Repo {
    /// A repository whose trunk is `develop` (no remote, so no `origin/HEAD`)
    /// with one change committed on `feature`.
    fn develop_trunk(config: Option<&str>) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = fixture_temp_dir().join(format!(
            "ripr-configured-base-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
        let repo = Self(dir);
        repo.git(&["init", "-q", "-b", "develop"])?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        repo.write("src/lib.rs", BASE_LIB)?;
        repo.write("tests/t.rs", TEST)?;
        if let Some(config) = config {
            repo.write("ripr.toml", config)?;
        }
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "-m", "base"])?;
        repo.git(&["checkout", "-q", "-b", "feature"])?;
        repo.write("src/lib.rs", NEW_LIB)?;
        repo.git(&["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(rel), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&self.0)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }

    fn ripr(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .arg("--root")
            .arg(&self.0)
            .current_dir(&self.0)
            .env_remove("GITHUB_ACTIONS")
            .env_remove("GITHUB_BASE_REF")
            .output()
            .map_err(|e| e.to_string())
    }
}

impl Repo {
    /// Adds an `origin` remote (this repository's own path) that has no
    /// `refs/remotes/origin/HEAD`; no fetch is needed.
    fn add_origin_without_head(&self) -> Result<(), String> {
        self.git(&["remote", "add", "origin", &path_str(&self.0)])
    }

    /// Run with an explicit `--root`, for a subdirectory analysis root.
    fn ripr_at(&self, root: &Path, args: &[&str]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .arg("--root")
            .arg(root)
            .current_dir(&self.0)
            .env_remove("GITHUB_ACTIONS")
            .env_remove("GITHUB_BASE_REF")
            .output()
            .map_err(|e| e.to_string())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn path_str(path: &Path) -> String {
    path.display().to_string()
}

/// The `base` the JSON output says it compared against.
fn json_base(out: &Output) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("{e}: {}\n{}", text(&out.stdout), text(&out.stderr)))?;
    value["base"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no base field: {}", text(&out.stdout)))
}

const CONFIG_DEVELOP: &str = "[analysis]\nbase_ref = \"develop\"\n";

#[test]
fn trunk_without_the_key_has_no_default_base() -> Result<(), String> {
    let repo = Repo::develop_trunk(None)?;
    let out = repo.ripr(&["check"])?;
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("could not resolve a default base"),
        "{}",
        text(&out.stderr)
    );
    assert!(
        text(&out.stderr).contains("set `analysis.base_ref` under `[analysis]` in ripr.toml"),
        "{}",
        text(&out.stderr)
    );
    Ok(())
}

#[test]
fn configured_base_ref_resolves_a_develop_trunk_and_is_disclosed() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some(CONFIG_DEVELOP))?;
    let out = repo.ripr(&["check"])?;
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stderr.contains("base `develop` (from analysis.base_ref in ripr.toml)"),
        "{stderr}"
    );
    assert!(!stdout.contains("could not resolve"), "{stdout}");
    let json = repo.ripr(&["check", "--json"])?;
    assert_eq!(json_base(&json)?, "develop", "{}", text(&json.stderr));
    Ok(())
}

#[test]
fn configured_base_ref_outranks_automatic_resolution() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some(CONFIG_DEVELOP))?;
    // A `main` branch at HEAD would win the automatic search (empty range);
    // the configured `develop` must still be the base.
    repo.git(&["branch", "main"])?;
    let out = repo.ripr(&["check"])?;
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stderr.contains("base `develop` (from analysis.base_ref in ripr.toml)"),
        "{stderr}"
    );
    let json = repo.ripr(&["check", "--json"])?;
    assert_eq!(json_base(&json)?, "develop", "{}", text(&json.stderr));
    // Control: the same repository without the key picks `main`.
    let auto = Repo::develop_trunk(Some("[analysis]\nmode = \"draft\"\n"))?;
    auto.git(&["branch", "main"])?;
    let auto_out = auto.ripr(&["check", "--json"])?;
    assert!(
        !text(&auto_out.stderr).contains("from analysis.base_ref"),
        "{}",
        text(&auto_out.stderr)
    );
    assert_eq!(json_base(&auto_out)?, "main", "{}", text(&auto_out.stderr));
    Ok(())
}

#[test]
fn explicit_base_overrides_the_configured_ref() -> Result<(), String> {
    // The configured ref names nothing here; an explicit --base must not
    // consult it.
    let repo = Repo::develop_trunk(Some("[analysis]\nbase_ref = \"release\"\n"))?;
    let out = repo.ripr(&["check", "--base", "develop"])?;
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(!stderr.contains("from analysis.base_ref"), "{stderr}");
    assert!(!stderr.contains("release"), "{stderr}");
    Ok(())
}

#[test]
fn unresolvable_configured_ref_refuses_naming_the_key() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some("[analysis]\nbase_ref = \"release\"\n"))?;
    // `develop` is a perfectly good automatic candidate only if it were
    // main/master; the refusal must not fall back to anything.
    repo.git(&["branch", "main"])?;
    let out = repo.ripr(&["check"])?;
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(2), "{stdout}\n{stderr}");
    assert!(stderr.contains("analysis.base_ref"), "{stderr}");
    assert!(stderr.contains("ripr.toml"), "{stderr}");
    // The explicit destination matters: a plain `git fetch origin release`
    // writes only FETCH_HEAD in a single-branch clone. The harness passes an
    // absolute `--root`, so each command is bound to it with `git -C`.
    let root = repo.0.display().to_string();
    // `base_advice::git_in_root_prefix` renders the root through
    // `root_path_display`: Windows spells `\` as `/`, Unix keeps the selected
    // path's characters exactly. Assert the one spelling this host documents,
    // so a regression back to a native `display()` on Windows fails here
    // instead of matching the other spelling.
    // Residual: the fixture temp root has no whitespace, so `shell_arg` leaves
    // it unquoted and this asserts the unquoted `git -C <shown>` form. A
    // spaced root path would be rendered quoted by `shell_arg`; that quoting
    // case is not covered by this fixture.
    if root.chars().any(char::is_whitespace) {
        return Err(format!(
            "fixture precondition: temp root `{root}` contains whitespace; this assertion covers only an unquoted root"
        ));
    }
    let shown = if cfg!(windows) {
        root.replace('\\', "/")
    } else {
        root.clone()
    };
    assert!(
        stderr.contains(&format!(
            "git -C {shown} fetch origin refs/heads/release:refs/heads/release"
        )),
        "{stderr}"
    );
    if shown != root {
        assert!(!stderr.contains(&format!("git -C {root} ")), "{stderr}");
    }
    assert!(
        stderr.contains("fetch origin refs/heads/release:refs/remotes/origin/release"),
        "{stderr}"
    );
    assert!(!stderr.contains("fetch origin release"), "{stderr}");
    assert!(
        stderr.contains("analysis.base_ref = \"origin/release\""),
        "{stderr}"
    );
    assert!(stderr.contains("--base <ref>"), "{stderr}");
    assert!(!stdout.contains("base main"), "{stdout}");
    Ok(())
}

#[test]
fn every_default_base_consumer_honors_the_key() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some(CONFIG_DEVELOP))?;

    let diff = repo.ripr(&["diff"])?;
    assert!(
        diff.status.success(),
        "{}\n{}",
        text(&diff.stdout),
        text(&diff.stderr)
    );
    let diff_json = repo.ripr(&["diff", "--json"])?;
    assert_eq!(json_base(&diff_json)?, "develop");

    let pilot = repo.ripr(&["pilot"])?;
    let pilot_all = format!("{}\n{}", text(&pilot.stdout), text(&pilot.stderr));
    assert!(pilot.status.success(), "{pilot_all}");
    assert!(pilot_all.contains("since develop"), "{pilot_all}");

    let doctor = repo.ripr(&["doctor"])?;
    let doctor_all = format!("{}\n{}", text(&doctor.stdout), text(&doctor.stderr));
    assert!(
        doctor_all.contains("Default base `develop` has a merge base"),
        "{doctor_all}"
    );
    // origin/HEAD no longer governs the base, so its advisory is not shown
    // even though this repository has an `origin` without `origin/HEAD`.
    repo.add_origin_without_head()?;
    let with_origin = repo.ripr(&["doctor"])?;
    let with_origin_all = format!(
        "{}\n{}",
        text(&with_origin.stdout),
        text(&with_origin.stderr)
    );
    assert!(
        with_origin_all.contains("Default base `develop` has a merge base"),
        "{with_origin_all}"
    );
    assert!(
        !with_origin_all.contains("origin/HEAD is missing"),
        "{with_origin_all}"
    );

    // Control: the same remote with an automatic base (`main`) does emit it,
    // so the assertion above fails if the `base_configured` guard is removed.
    let auto = Repo::develop_trunk(None)?;
    auto.git(&["branch", "main"])?;
    auto.add_origin_without_head()?;
    let auto_doctor = auto.ripr(&["doctor"])?;
    let auto_all = format!(
        "{}\n{}",
        text(&auto_doctor.stdout),
        text(&auto_doctor.stderr)
    );
    assert!(auto_all.contains("origin/HEAD is missing"), "{auto_all}");

    // The same repository without the key is the control: each one stops.
    let bare = Repo::develop_trunk(None)?;
    let bare_doctor = bare.ripr(&["doctor"])?;
    let bare_all = format!(
        "{}\n{}",
        text(&bare_doctor.stdout),
        text(&bare_doctor.stderr)
    );
    assert!(bare_all.contains("default base"), "{bare_all}");
    Ok(())
}

#[test]
fn malformed_base_ref_is_a_config_error_that_does_not_echo_the_value() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some("[analysis]\nbase_ref = \"--secret canary\"\n"))?;
    let out = repo.ripr(&["config", "validate"])?;
    let all = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "{all}");
    assert!(all.contains("analysis.base_ref"), "{all}");
    assert!(!all.contains("canary"), "{all}");
    let _ = path_str(&repo.0);
    Ok(())
}

#[test]
fn doctor_json_does_not_carry_the_rejected_base_ref_value() -> Result<(), String> {
    for bad in [
        "-secret_canary",
        "two words_secret_canary",
        "bidi\\u202Esecret_canary",
        "tab\\tsecret_canary",
    ] {
        let repo = Repo::develop_trunk(Some(&format!("[analysis]\nbase_ref = \"{bad}\"\n")))?;
        let out = repo.ripr(&["doctor", "--json"])?;
        let all = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
        assert!(!all.contains("secret_canary"), "{bad}: {all}");
        // The field and location remain so the finding is still actionable.
        assert!(all.contains("analysis.base_ref"), "{bad}: {all}");
        assert!(all.contains("config_validation"), "{bad}: {all}");
    }
    Ok(())
}

#[test]
fn advised_fetch_makes_the_configured_ref_resolve_in_a_single_branch_clone() -> Result<(), String> {
    // The remote has `develop` and `feature`; the clone tracks only `feature`.
    let remote = Repo::develop_trunk(None)?;
    let clone_dir =
        fixture_temp_dir().join(format!("ripr-configured-base-clone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&clone_dir);
    let cloned = Command::new("git")
        .args(["clone", "-q", "--single-branch", "--branch", "feature"])
        .arg(path_str(&remote.0))
        .arg(&clone_dir)
        .output()
        .map_err(|e| e.to_string())?;
    assert!(cloned.status.success(), "{}", text(&cloned.stderr));
    let clone = Repo(clone_dir);
    clone.write("ripr.toml", "[analysis]\nbase_ref = \"origin/develop\"\n")?;
    clone.git(&["add", "ripr.toml"])?;
    clone.git(&["commit", "-q", "-m", "config"])?;

    let refused = clone.ripr(&["check"])?;
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused.stderr));

    // A plain `git fetch origin develop` would leave this refused (FETCH_HEAD
    // only); the advised explicit destination resolves it.
    clone.git(&["fetch", "-q", "origin", "develop"])?;
    assert_eq!(
        clone.ripr(&["check"])?.status.code(),
        Some(2),
        "plain fetch must not resolve origin/develop"
    );
    clone.git(&[
        "fetch",
        "-q",
        "origin",
        "refs/heads/develop:refs/remotes/origin/develop",
    ])?;
    let resolved = clone.ripr(&["check", "--json"])?;
    assert_eq!(
        json_base(&resolved)?,
        "origin/develop",
        "{}",
        text(&resolved.stderr)
    );
    Ok(())
}

#[test]
fn well_formed_base_ref_validates() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some(CONFIG_DEVELOP))?;
    let out = repo.ripr(&["config", "validate"])?;
    assert!(
        out.status.success(),
        "{}\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    Ok(())
}

#[test]
fn subdirectory_root_discovers_the_configured_base() -> Result<(), String> {
    // The repository root has no config; the analysis root `sub` does.
    let repo = Repo::develop_trunk(None)?;
    std::fs::create_dir_all(repo.0.join("sub")).map_err(|e| e.to_string())?;
    repo.write("sub/ripr.toml", CONFIG_DEVELOP)?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "-m", "sub config"])?;
    let sub = repo.0.join("sub");
    let out = repo.ripr_at(&sub, &["diff", "--json"])?;
    assert_eq!(json_base(&out)?, "develop", "{}", text(&out.stderr));
    // pr-evidence resolves from the same analysis root, not the repo root.
    let evidence = repo.ripr_at(&sub, &["pr-evidence"])?;
    let all = format!("{}\n{}", text(&evidence.stdout), text(&evidence.stderr));
    assert!(evidence.status.success(), "{all}");
    assert!(!all.contains("could not resolve a default base"), "{all}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_config_outside_the_repository_is_refused() -> Result<(), String> {
    let repo = Repo::develop_trunk(None)?;
    let outside = fixture_temp_dir().join(format!("ripr-outside-base-{}.toml", std::process::id()));
    std::fs::write(&outside, CONFIG_DEVELOP).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, repo.0.join("ripr.toml")).map_err(|e| e.to_string())?;
    // `check` loads the configuration first and refuses through the loader
    // (#14310); `pr-evidence` does not, so it reaches the resolver's own guard.
    let out = repo.ripr(&["pr-evidence"])?;
    let _ = std::fs::remove_file(&outside);
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stderr.contains("could not resolve the default base because ripr.toml cannot be used"),
        "{stderr}"
    );
    assert!(stderr.contains("ripr config validate"), "{stderr}");
    assert!(!stdout.contains("develop"), "{stdout}");
    Ok(())
}

#[test]
fn malformed_config_refuses_the_default_base_instead_of_falling_back() -> Result<(), String> {
    let repo = Repo::develop_trunk(Some("[analysis\nbase_ref = \"develop\"\n"))?;
    // `main` would win the automatic search; a broken file must not hide
    // behind it.
    repo.git(&["branch", "main"])?;
    // `check` loads the configuration first and reports it itself.
    let check = repo.ripr(&["check"])?;
    assert_eq!(check.status.code(), Some(2), "{}", text(&check.stderr));
    assert!(text(&check.stderr).contains("invalid ripr.toml"));
    // `pr-evidence` does not load the configuration first, so it reaches the
    // default-base resolver, which refuses by name instead of choosing `main`.
    let out = repo.ripr(&["pr-evidence"])?;
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.contains("ripr.toml"), "{stderr}");
    assert!(stderr.contains("ripr config validate"), "{stderr}");
    assert!(stderr.contains("--base <ref>"), "{stderr}");
    assert!(!stdout.contains("main"), "{stdout}");
    // An explicit base bypasses the broken file as documented.
    let explicit = repo.ripr(&["diff", "--base", "develop", "--json"])?;
    assert_eq!(json_base(&explicit)?, "develop");
    Ok(())
}
