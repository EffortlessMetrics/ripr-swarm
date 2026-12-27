//! Build and run the embedded Go program with the user's Go toolchain.

use super::packet::{self, Packet};
use crate::analysis::diff::ChangedFile;
use crate::git::{ChildWait, poll_child};
use crate::process_owner::OwnedProcess;
use crate::process_owner::program_path::{
    ProgramResolution, drop_relative_path_entries, resolve_program_outside_root,
};
use serde_json::json;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Opens every reason for a Go run that started and did not finish, so the
/// pipeline records a failed run and not a missing toolchain.
pub(crate) const GO_FACTS_FAILURE_REASON_PREFIX: &str = "go facts:";

const SOURCES: &[(&str, &str)] = &[
    ("changes.go", include_str!("facts/changes.go")),
    ("eval.go", include_str!("facts/eval.go")),
    ("graph.go", include_str!("facts/graph.go")),
    ("interp.go", include_str!("facts/interp.go")),
    ("load.go", include_str!("facts/load.go")),
    ("main.go", include_str!("facts/main.go")),
    ("native.go", include_str!("facts/native.go")),
    ("stdlib.go", include_str!("facts/stdlib.go")),
    ("value.go", include_str!("facts/value.go")),
];
const GO_MOD: &str = "module ripr-go-facts\n\ngo 1.22\n";
const BUILD_DEADLINE: Duration = Duration::from_secs(120);
/// How long the program may work on one module, and the harder limit after
/// which its process is ended.
const FACTS_BUDGET: Duration = Duration::from_secs(60);
const FACTS_DEADLINE: Duration = Duration::from_secs(90);
const MAX_PACKET_BYTES: u64 = 32 * 1024 * 1024;

/// One child process, and what a person can do when it fails. A failed build
/// is about ripr and the Go installation, never about the analyzed project.
struct Step<'a> {
    what: &'a str,
    on_failure: &'a str,
    on_timeout: &'a str,
}

const BUILDING: Step<'static> = Step {
    what: "building ripr's own Go helper",
    on_failure: "this is not a problem in your project; check that `go version` prints 1.22 or newer and that the temporary directory has space, then rerun `ripr check`",
    on_timeout: "this is not a problem in your project; rerun `ripr check`, which is faster once Go has cached its standard library",
};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A private temporary directory, removed when the run ends.
struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Helper {
    workspace: Workspace,
    go: PathBuf,
    program: PathBuf,
}

impl Helper {
    pub(super) fn build(root: &Path) -> Result<Self, String> {
        let go = resolve_program_outside_root("go", root, false).map_err(|miss| match miss {
            ProgramResolution::NotFound => {
                "Go analysis needs the Go toolchain, and no `go` was found on PATH; install Go 1.22 or newer, then rerun `ripr check`".to_string()
            }
            ProgramResolution::InsideRoot(path) => format!(
                "Go analysis does not run the `go` inside the checkout ({}); put a Go toolchain from outside it first on PATH, then rerun `ripr check`",
                path.display()
            ),
        })?;
        let workspace = Workspace(create_workspace()?);
        let source = workspace.0.join("src");
        std::fs::create_dir(&source).map_err(|error| scratch_error(&source, &error))?;
        for (name, text) in SOURCES.iter().chain([&("go.mod", GO_MOD)]) {
            let path = source.join(name);
            std::fs::write(&path, text).map_err(|error| scratch_error(&path, &error))?;
        }
        let program = workspace
            .0
            .join(format!("ripr-go-facts{}", std::env::consts::EXE_SUFFIX));
        let mut command = go_command(&go);
        // The helper runs here, whatever workspace or target the user's shell
        // or their saved `go env -w` settings select for their own code.
        command
            .env("GOENV", "off")
            .env("GOWORK", "off")
            .env_remove("GOOS")
            .env_remove("GOARCH")
            .args([
                "build",
                "-trimpath",
                "-buildvcs=false",
                "-ldflags=-s -w",
                "-o",
            ])
            .arg(&program)
            .arg(".")
            .current_dir(&source);
        let helper = Self {
            workspace,
            go,
            program,
        };
        helper.execute(command, None, BUILD_DEADLINE, &BUILDING)?;
        Ok(helper)
    }

    pub(super) fn run(
        &self,
        root: &Path,
        module: &Path,
        files: &[&ChangedFile],
    ) -> Result<Packet, String> {
        let module_root = root.join(module);
        let module_root = module_root
            .canonicalize()
            .map_err(|error| scratch_error(&module_root, &error))
            .map(|path| without_verbatim_drive(&path))?;
        let request = json!({
            "root": module_root,
            "go": self.go,
            "budget_ms": u64::try_from(FACTS_BUDGET.as_millis()).unwrap_or(u64::MAX),
            "files": files.iter().map(|file| {
                let path = file.path.strip_prefix(module).unwrap_or(&file.path);
                json!({
                    "path": path.to_string_lossy().replace('\\', "/"),
                    "added": file.added_lines.iter().map(|line| line.line).collect::<Vec<_>>(),
                    "removed": file.removed_lines.iter()
                        .map(|line| json!({"line": line.line, "text": line.text}))
                        .collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        });
        let mut command = Command::new(&self.program);
        go_environment(&mut command);
        command.current_dir(&module_root);
        let place = if module.as_os_str().is_empty() {
            "the root module".to_string()
        } else {
            format!("the module in {}", module.display())
        };
        let step = Step {
            what: &format!("reading {place}"),
            on_failure: &format!(
                "make sure `go build ./...` works in {place}, then rerun `ripr check`"
            ),
            on_timeout: "rerun `ripr check` on a smaller diff",
        };
        let output = self.execute(
            command,
            Some(request.to_string().as_bytes()),
            FACTS_DEADLINE,
            &step,
        )?;
        packet::parse(&output).map_err(|error| format!("{GO_FACTS_FAILURE_REASON_PREFIX} {error}; rerun `ripr check`, and report this if it repeats"))
    }

    /// Runs one command with files for its streams, so that neither side can
    /// block on a full pipe, and returns standard output.
    fn execute(
        &self,
        mut command: Command,
        input: Option<&[u8]>,
        deadline: Duration,
        step: &Step<'_>,
    ) -> Result<Vec<u8>, String> {
        let what = step.what;
        let name = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = |kind: &str| self.workspace.0.join(format!("{name}.{kind}"));
        let (stdin, stdout, stderr) = (path("in"), path("out"), path("err"));
        let create =
            |path: &Path| File::create_new(path).map_err(|error| scratch_error(path, &error));
        if let Some(input) = input {
            std::fs::write(&stdin, input).map_err(|error| scratch_error(&stdin, &error))?;
            let file = File::open(&stdin).map_err(|error| scratch_error(&stdin, &error))?;
            command.stdin(Stdio::from(file));
        } else {
            command.stdin(Stdio::null());
        }
        command.stdout(create(&stdout)?).stderr(create(&stderr)?);
        let fail = |detail: String| format!("{GO_FACTS_FAILURE_REASON_PREFIX} {what} {detail}");
        let mut child = OwnedProcess::spawn_isolated(command).map_err(|error| {
            fail(format!(
                "could not start: {error}; check the Go installation, then rerun `ripr check`"
            ))
        })?;
        match poll_child(&mut child, Some(deadline), what) {
            ChildWait::Exited(status) if status.success() => {}
            ChildWait::Exited(status) => {
                let text = std::fs::read(&stderr).unwrap_or_default();
                let text = String::from_utf8_lossy(&text);
                let text: String = text.trim().chars().take(600).collect();
                return Err(fail(format!(
                    "stopped with {status}: {text}; {}",
                    step.on_failure
                )));
            }
            ChildWait::TimedOut(_) => {
                return Err(fail(format!(
                    "took longer than {} seconds; {}",
                    deadline.as_secs(),
                    step.on_timeout
                )));
            }
            ChildWait::Cancelled(error) => return Err(error.to_string()),
            ChildWait::WaitFailed(error) => {
                return Err(fail(format!(
                    "could not be waited for: {error}; rerun `ripr check`"
                )));
            }
            ChildWait::CleanupFailed(message) => {
                return Err(fail(format!(
                    "could not be cleaned up: {message}; rerun `ripr check`"
                )));
            }
        }
        let size = std::fs::metadata(&stdout).map_or(0, |meta| meta.len());
        if size > MAX_PACKET_BYTES {
            return Err(fail(format!(
                "wrote {size} bytes, over the {MAX_PACKET_BYTES}-byte limit; rerun `ripr check` on a smaller diff"
            )));
        }
        std::fs::read(&stdout).map_err(|error| scratch_error(&stdout, &error))
    }
}

/// `canonicalize` gives `\\?\C:\...` on Windows, which `go list` does not
/// match against the package directories it prints. A verbatim UNC path keeps
/// its prefix, because dropping it changes what the path means.
pub(super) fn without_verbatim_drive(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn go_command(go: &Path) -> Command {
    let mut command = Command::new(go);
    go_environment(&mut command);
    command
}

/// Offline, without cgo, and with the installed toolchain only: a `toolchain`
/// line in the project's `go.mod` must not start a download.
fn go_environment(command: &mut Command) {
    drop_relative_path_entries(command);
    command
        .env("GOPROXY", "off")
        .env("GOSUMDB", "off")
        .env("GOTOOLCHAIN", "local")
        .env("CGO_ENABLED", "0")
        .env("GOFLAGS", "")
        .env("GO111MODULE", "on");
}

fn scratch_error(path: &Path, error: &std::io::Error) -> String {
    format!(
        "{GO_FACTS_FAILURE_REASON_PREFIX} cannot use {}: {error}; check the permissions and free space of that location, then rerun `ripr check`",
        path.display()
    )
}

fn create_workspace() -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "ripr-go-facts-{}-{}-{nanos}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        // The built program runs from here, so no one else may write to it.
        builder.mode(0o700);
    }
    // Not recursive: an existing path, planted or stale, is refused.
    builder
        .create(&path)
        .map_err(|error| scratch_error(&path, &error))?;
    Ok(path)
}
