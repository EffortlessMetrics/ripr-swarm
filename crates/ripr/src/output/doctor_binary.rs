//! Which `ripr` binary is running, and which one `ripr` on PATH names.
//!
//! A Cargo build output directory (`target/<profile>`) first on PATH silently
//! replaces the installed release for every command, CI step, and editor that
//! runs `ripr` (#3797 control 9). Doctor names that substitution and the
//! running binary's commit. It is advisory: a workspace build on PATH is a
//! legitimate development setup, so it never fails the report.

use crate::build_identity;
use crate::output::path::human_path;
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The binary identity section of `ripr doctor --json` (`binary`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorBinaryIdentity {
    /// The `ripr --version` line of the running binary.
    pub(crate) version: String,
    /// The full commit the running binary was built from, when recorded.
    pub(crate) commit: Option<String>,
    /// Whether the crate sources differed from `commit` at build time.
    pub(crate) commit_dirty: bool,
    /// The running executable, when the platform reports it.
    pub(crate) executable: Option<String>,
    /// Whether the running executable sits in a Cargo build output directory.
    pub(crate) executable_is_cargo_build_output: bool,
    /// The first `ripr` found on PATH, resolved through symlinks.
    pub(crate) path_ripr: Option<String>,
    /// Whether that PATH `ripr` sits in a Cargo build output directory.
    pub(crate) path_ripr_is_cargo_build_output: bool,
    /// Whether that PATH `ripr` is the running executable; `None` when
    /// either side is unknown.
    pub(crate) path_ripr_is_running_executable: Option<bool>,
    /// Advisory findings; they never fail doctor.
    pub(crate) warnings: Vec<String>,
    /// Project config files that launch `ripr` by bare name while no `ripr`
    /// is on PATH (#10347). Not serialized: the same fact is the entry in
    /// `warnings`, which JSON and the default human screen both render.
    #[serde(skip)]
    pub(crate) missing_path_dependents: Vec<String>,
}

impl DoctorBinaryIdentity {
    /// Record project configs that launch `ripr` by name (#10347). Only a
    /// missing PATH `ripr` makes them unlaunchable, so any other state leaves
    /// the identity unchanged.
    pub(crate) fn with_path_dependents(mut self, dependents: Vec<String>) -> Self {
        if self.path_ripr.is_none() && !dependents.is_empty() {
            self.warnings.push(format!(
                "`ripr` is not on this shell's PATH, but {} start it by name, so those editor or agent \
                 integrations may not be able to launch it; install ripr or put its directory on PATH",
                dependents.join(", ")
            ));
            self.missing_path_dependents = dependents;
        }
        self
    }

    /// The warning the human screen spells as a `~` advisory line: only the
    /// missing-PATH-with-dependent-config case, because it is a repair signal.
    pub(crate) fn compact_path_advisory(&self) -> Option<&str> {
        if self.missing_path_dependents.is_empty() {
            return None;
        }
        self.warnings.last().map(String::as_str)
    }

    /// Human doctor lines: identity first, then any warnings.
    pub(crate) fn human_lines(&self) -> Vec<String> {
        self.human_lines_for_host(cfg!(windows))
    }

    /// [`Self::human_lines`] for an explicit host separator rule (#4378): a
    /// canonical Windows executable with a verbatim `\\?\` drive prefix renders
    /// as the plain slash path, matching every other doctor path line.
    fn human_lines_for_host(&self, windows: bool) -> Vec<String> {
        let show = |path: &str| crate::output::path::human_path_text(path, windows);
        let mut lines = vec![match &self.executable {
            Some(executable) => {
                format!("- ripr binary: {} at {}", self.version, show(executable))
            }
            None => format!("- ripr binary: {}", self.version),
        }];
        lines.push(
            match (&self.path_ripr, self.path_ripr_is_running_executable) {
                (Some(path), Some(true)) => {
                    format!("- ripr on PATH: {} (this binary)", show(path))
                }
                (Some(path), _) => format!("- ripr on PATH: {}", show(path)),
                (None, _) => "- ripr on PATH: none found".to_string(),
            },
        );
        lines.extend(
            self.warnings
                .iter()
                .map(|warning| format!("- warning: {warning}")),
        );
        lines
    }
}

/// Probe the running binary and the process PATH.
pub(crate) fn probe_binary_identity(root: &Path) -> DoctorBinaryIdentity {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let names = ripr_executable_names(std::env::var_os("PATHEXT").as_deref());
    evaluate_binary_identity(
        std::env::current_exe().ok(),
        first_on_path(&path_var, &names),
    )
    .with_path_dependents(ripr_config_dependents(root))
}

/// Project MCP configs that may launch the server by name, with the key each
/// client keeps its server definitions under (VS Code: `servers`; Claude Code
/// and Cursor: `mcpServers`).
const RIPR_LAUNCH_CONFIGS: [(&str, &str); 3] = [
    (".mcp.json", "mcpServers"),
    (".vscode/mcp.json", "servers"),
    (".cursor/mcp.json", "mcpServers"),
];

/// The configs under `root` with a server definition whose `"command"` is the
/// bare name `ripr` (a path-qualified command does not depend on PATH). A
/// `command` outside the server container, and unreadable or malformed files,
/// are not dependents.
fn ripr_config_dependents(root: &Path) -> Vec<String> {
    RIPR_LAUNCH_CONFIGS
        .iter()
        .filter(|(name, servers_key)| {
            crate::bounded_input::read_repository_artifact(root.join(name))
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .is_some_and(|value| launches_ripr_by_name(&value, servers_key))
        })
        .map(|(name, _)| (*name).to_string())
        .collect()
}

/// A local MCP command can use stdio when the transport is omitted or explicit
/// stdio. A URL describes a remote endpoint, even beside a command field.
pub(crate) fn mcp_entry_uses_stdio(entry: &serde_json::Value) -> bool {
    entry.get("url").is_none()
        && entry
            .get("type")
            .is_none_or(|kind| kind.as_str() == Some("stdio"))
}

fn launches_ripr_by_name(document: &serde_json::Value, servers_key: &str) -> bool {
    document
        .get(servers_key)
        .and_then(serde_json::Value::as_object)
        .is_some_and(|servers| {
            servers.values().any(|server| {
                mcp_entry_uses_stdio(server)
                    && server
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|command| matches!(command, "ripr" | "ripr.exe"))
            })
        })
}

fn evaluate_binary_identity(
    current_exe: Option<PathBuf>,
    path_ripr: Option<PathBuf>,
) -> DoctorBinaryIdentity {
    let executable = current_exe.map(|path| resolve(&path));
    // The directory PATH lists is what a user edits; the resolved file is
    // what runs. They differ when the PATH entry is a symlink.
    let path_dir = path_ripr
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    let path_ripr = path_ripr.map(|path| resolve(&path));
    let path_ripr_is_cargo_build_output = path_ripr.as_deref().is_some_and(is_cargo_build_output);
    // Only two fully resolved paths are comparable: a path that could not be
    // canonicalized may still name the same file, so the answer is unknown.
    let path_ripr_is_running_executable = match (&executable, &path_ripr) {
        (Some(executable), Some(path_ripr))
            if is_resolved(executable) && is_resolved(path_ripr) =>
        {
            Some(executable == path_ripr)
        }
        _ => None,
    };
    let executable_is_cargo_build_output = executable.as_deref().is_some_and(is_cargo_build_output);
    let mut warnings = Vec::new();
    if let (Some(path), Some(dir), true) = (
        path_ripr.as_deref(),
        path_dir.as_deref(),
        path_ripr_is_cargo_build_output,
    ) {
        warnings.push(format!(
            "`ripr` on PATH is Cargo build output at {}, not an installed binary; commands, CI \
             steps, and editors that run `ripr` get that workspace build. Put an installed ripr \
             earlier on PATH or remove {} from PATH",
            human_path(path),
            human_path(dir)
        ));
    }
    // #9097: a running Cargo build output beside a different installed PATH
    // `ripr` is the normal contributor setup, not a mismatch worth a warning.
    if !executable_is_cargo_build_output
        && let (Some(executable), Some(path), Some(false)) = (
            executable.as_deref(),
            path_ripr.as_deref(),
            path_ripr_is_running_executable,
        )
    {
        warnings.push(format!(
            "`ripr` on PATH is {}, not the running binary {}; this report describes the running \
             binary, and unless that PATH entry is a shim that launches it, commands that run \
             `ripr` get a different binary",
            human_path(path),
            human_path(executable)
        ));
    }
    DoctorBinaryIdentity {
        version: build_identity::version_line(),
        commit: build_identity::commit().map(str::to_string),
        commit_dirty: build_identity::commit_dirty(),
        executable_is_cargo_build_output,
        // #5252 item 5: the human lines already normalize through
        // `human_path_text` (#4378); the stored (and JSON-serialized) form
        // must match instead of leaking the verbatim `\\?\` prefix and
        // native separators beside slash-spelled fields. All comparisons
        // above already ran on the resolved paths.
        executable: executable.map(|path| human_path(&path)),
        path_ripr: path_ripr.map(|path| human_path(&path)),
        path_ripr_is_cargo_build_output,
        path_ripr_is_running_executable,
        warnings,
        missing_path_dependents: Vec::new(),
    }
}

/// Whether `path` is already its own canonical form, that is, `resolve`
/// succeeded on it.
fn is_resolved(path: &Path) -> bool {
    std::fs::canonicalize(path).is_ok_and(|canonical| canonical == path)
}

/// Resolve symlinks so a PATH link into `target/release` is recognized; an
/// unresolvable path is kept as given.
fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether `executable` sits in a Cargo profile output directory
/// (`<target-dir>/[<triple>/]<profile>/`). Recognize both the legacy
/// bookkeeping directories and Cargo 1.100's profile locks plus build
/// directory. This is an advisory layout heuristic, not provenance proof:
/// `cargo install` copies only the binary into its `bin` directory, while
/// a separately configured Cargo build directory may omit these markers.
fn is_cargo_build_output(executable: &Path) -> bool {
    executable.parent().is_some_and(|profile| {
        (profile.join("deps").is_dir() && profile.join(".fingerprint").is_dir())
            || (profile.join("build").is_dir()
                && profile.join(".cargo-artifact-lock").is_file()
                && profile.join(".cargo-build-lock").is_file())
    })
}

/// File names that run `ripr` from a PATH directory: `ripr` on Unix, and
/// `ripr` plus each `PATHEXT` extension on Windows.
fn ripr_executable_names(pathext: Option<&OsStr>) -> Vec<OsString> {
    if cfg!(windows) {
        let pathext = pathext
            .and_then(OsStr::to_str)
            .unwrap_or(".COM;.EXE;.BAT;.CMD");
        pathext
            .split(';')
            .filter(|extension| !extension.is_empty())
            .map(|extension| OsString::from(format!("ripr{}", extension.to_ascii_lowercase())))
            .collect()
    } else {
        vec![OsString::from("ripr")]
    }
}

/// The first executable named in `names` across the PATH directories, in PATH
/// order.
fn first_on_path(path_var: &OsStr, names: &[OsString]) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| is_executable_file(candidate))
        })
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests;
