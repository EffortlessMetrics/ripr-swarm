//! Exercise the retained workflow block: command status and package cwd are
//! independent literal oracles. No real Cargo build or publication is invoked.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const WORKFLOW: &str = include_str!("../../../../.github/workflows/ci.yml");
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn production_shell() -> TestResult<String> {
    let marker = "      - name: Publish dry-run (release surface)\n";
    assert_eq!(WORKFLOW.matches(marker).count(), 1);
    let (_, step) = WORKFLOW.split_once(marker).ok_or("production step")?;
    let (step, _) = step.split_once("      - name:").ok_or("next step")?;
    let (_, body) = step.split_once("        run: |\n").ok_or("shell block")?;
    let script = body
        .lines()
        .map(|line| line.strip_prefix("          ").ok_or("shell indentation"))
        .collect::<Result<Vec<_>, _>>()?
        .join("\n");
    assert!(!script.trim().is_empty());
    Ok(script)
}

struct Fixture {
    root: PathBuf,
    package: PathBuf,
}

impl Fixture {
    fn new(case: &str) -> TestResult<Self> {
        let root = std::env::temp_dir().join(format!(
            "ripr-unlocked-status-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(std::env::temp_dir())?;
        fs::create_dir(&root)?;
        let package = root.join("runner temp/ripr-0.11.0");
        let fixture = Self { root, package };
        fs::create_dir(fixture.root.join("checkout"))?;
        // A real source checkout already has a lockfile. Without this, a
        // swallowed cd failure could coincidentally fail at the next rm and
        // satisfy the expected exit without enforcing the cwd boundary.
        fs::write(fixture.root.join("checkout/Cargo.lock"), "source lock\n")?;
        fs::create_dir(fixture.root.join("bin"))?;
        fs::create_dir_all(fixture.package.parent().ok_or("package parent")?)?;
        if case != "missing_package" {
            fs::create_dir(&fixture.package)?;
            if case == "lock_failure" {
                fs::create_dir(fixture.package.join("Cargo.lock"))?;
            } else {
                fs::write(fixture.package.join("Cargo.lock"), "original lock\n")?;
            }
        }
        if case == "unavailable" {
            fixture.executable(
                "cargo",
                &format!("#!{}\n", fixture.root.join("missing-interpreter").display()),
            )?;
        } else {
            fixture.executable(
                "cargo",
                r#"#!/bin/bash
printf '%s|%s|%s\n' "$1" "$PWD" "$*" >> "$TRACE"
case "$1" in
  xtask)
    [ "$CASE" != package_failure ] || exit 17
    if [ "$CASE" = timeout ]; then
      # Expire only after this call is on the trace: SIGALRM is GNU timeout's own
      # timer signal, and timeout leads this process group (field 5 of stat). It
      # is asleep once it waits on the shell. The one second lets a step that
      # does not wait for this command record the commands it goes on to run.
      read -r _ _ _ _ group _ < /proc/$$/stat
      /bin/sleep 1
      state=
      until [ "$state" = S ]; do
        # A step that ended early leaves timeout exited, unreaped while this
        # stub holds its output pipe. Exit so the assertions can report it.
        read -r _ _ state _ < "/proc/$group/stat" || exit 70
        [ "$state" != Z ] || exit 70
      done
      kill -ALRM "$group"
      exec /bin/sleep 90
    fi
    ;;
  pkgid)
    [ "$CASE" != identity_failure ] || exit 19
    [ "$CASE" != empty_identity ] || exit 0
    printf '%s\n' 'path+file:///fixture#0.11.0'
    ;;
  generate-lockfile)
    [ "$CASE" != resolution_failure ] || exit 29
    [ ! -e Cargo.lock ] || exit 61
    printf '%s\n' 'regenerated lock' > Cargo.lock
    ;;
  check) [ "$CASE" != check_failure ] || exit 37 ;;
  *) exit 63 ;;
esac
"#,
            )?;
        }
        fixture.executable(
            "tar",
            r#"#!/bin/bash
printf 'tar|%s|%s\n' "$PWD" "$*" >> "$TRACE"
[ "$CASE" != extraction_failure ] || exit 23
"#,
        )?;
        Ok(fixture)
    }

    fn executable(&self, name: &str, source: &str) -> TestResult {
        let path = self.root.join("bin").join(name);
        fs::write(&path, source)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        Ok(())
    }

    fn run(&self, script: &str, case: &str, pipefail: bool) -> TestResult<Output> {
        // GNU timeout bounds the shell and its stub children together. This is
        // the same Linux test prerequisite as rust_only_routing.rs, and where an
        // image's `timeout` is another implementation GNU's is `gnutimeout`. The
        // 60 s is a hang guard for every case: the timeout case expires by
        // signal, so no case depends on how fast the runner starts it (#11602).
        let gnu = Path::new("/usr/bin/gnutimeout");
        let mut command = Command::new(if gnu.exists() {
            gnu
        } else {
            Path::new("/usr/bin/timeout")
        });
        command.args([
            "--kill-after=1s",
            "60s",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-e",
        ]);
        if pipefail {
            command.args(["-o", "pipefail"]);
        }
        Ok(command
            .args(["-c", script])
            .current_dir(self.root.join("checkout"))
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env(
                "RUNNER_TEMP",
                self.package.parent().ok_or("package parent")?,
            )
            .env("CASE", case)
            .env("TRACE", self.root.join("trace"))
            .env("LC_ALL", "C")
            .output()?)
    }

    fn trace(&self) -> TestResult<Vec<String>> {
        let path = self.root.join("trace");
        if !path.exists() {
            return Ok(Vec::new());
        }
        Ok(fs::read_to_string(path)?
            .lines()
            .map(str::to_owned)
            .collect())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn unlocked_success_resolves_identity_once_and_checks_only_regenerated_package() -> TestResult {
    let script = production_shell()?;
    for pipefail in [false, true] {
        let fixture = Fixture::new("success")?;
        let output = fixture.run(&script, "success", pipefail)?;
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let trace = fixture.trace()?;
        let commands: Vec<_> = trace.iter().map(|line| line.split('|').next()).collect();
        assert_eq!(
            commands,
            [
                Some("xtask"),
                Some("pkgid"),
                Some("tar"),
                Some("tar"),
                Some("generate-lockfile"),
                Some("check")
            ]
        );
        let checkout = fixture.root.join("checkout");
        assert_eq!(
            trace[0],
            format!("xtask|{}|xtask publish-dry-run", checkout.display())
        );
        assert_eq!(
            trace[1],
            format!("pkgid|{}|pkgid -p ripr", checkout.display())
        );
        assert_eq!(
            trace[2],
            format!(
                "tar|{}|xzf target/package/ripr-contract-0.11.0.crate -C {}",
                checkout.display(),
                fixture.package.parent().ok_or("package parent")?.display()
            )
        );
        assert_eq!(
            trace[3],
            format!(
                "tar|{}|xzf target/package/ripr-0.11.0.crate -C {}",
                checkout.display(),
                fixture.package.parent().ok_or("package parent")?.display()
            )
        );
        assert_eq!(
            trace[4],
            format!(
                "generate-lockfile|{}|generate-lockfile",
                fixture.package.display()
            )
        );
        assert_eq!(
            trace[5],
            format!(
                "check|{}|check --target-dir {}/unlocked-target",
                fixture.package.display(),
                fixture.package.parent().ok_or("package parent")?.display()
            )
        );
        assert_eq!(
            fs::read_to_string(fixture.package.join("Cargo.lock"))?,
            "regenerated lock\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.root.join("checkout/Cargo.lock"))?,
            "source lock\n"
        );
    }
    Ok(())
}

#[test]
fn unlocked_prerequisite_failure_unavailable_and_timeout_never_reach_later_commands() -> TestResult
{
    let script = production_shell()?;
    for pipefail in [false, true] {
        for (case, exit, expected) in [
            ("package_failure", 17, vec!["xtask"]),
            ("identity_failure", 19, vec!["xtask", "pkgid"]),
            ("empty_identity", 1, vec!["xtask", "pkgid"]),
            ("extraction_failure", 23, vec!["xtask", "pkgid", "tar"]),
            ("missing_package", 1, vec!["xtask", "pkgid", "tar", "tar"]),
            ("lock_failure", 1, vec!["xtask", "pkgid", "tar", "tar"]),
            (
                "resolution_failure",
                29,
                vec!["xtask", "pkgid", "tar", "tar", "generate-lockfile"],
            ),
            (
                "check_failure",
                37,
                vec!["xtask", "pkgid", "tar", "tar", "generate-lockfile", "check"],
            ),
            ("unavailable", 127, vec![]),
            ("timeout", 124, vec!["xtask"]),
        ] {
            let fixture = Fixture::new(case)?;
            let output = fixture.run(&script, case, pipefail)?;
            let trace = fixture.trace()?;
            // A missing shebang interpreter exits 127 or 126 depending on the
            // Bash build ("bad interpreter" is 126 on hosted runners).
            let accepted: &[i32] = if case == "unavailable" {
                &[126, 127]
            } else {
                &[exit]
            };
            assert!(
                output
                    .status
                    .code()
                    .is_some_and(|code| accepted.contains(&code)),
                "case={case}, pipefail={pipefail}, accepted={accepted:?}, trace={trace:?}, {output:?}"
            );
            let commands: Vec<_> = trace
                .iter()
                .filter_map(|line| line.split('|').next())
                .collect();
            assert_eq!(commands, expected, "case={case}, pipefail={pipefail}");
        }
    }
    Ok(())
}
