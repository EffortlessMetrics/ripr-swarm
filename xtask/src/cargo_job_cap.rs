//! Build-job cap for local `precommit` on memory-constrained hosts (#13705).
//!
//! `ripr` and `xtask` are each one large compilation unit. On a 4-core,
//! 15 GB host, whole-workspace Clippy checks the `ripr` library test (about
//! 9.8 GB) and, beside it, an `xtask` unit. At Cargo's default job count that
//! run was stopped by the memory limit; at two jobs one run passed (12.8 GB
//! peak) and the next was stopped (13.6 GB). Only one job keeps the large
//! units apart.
//!
//! Local `precommit` therefore sets `CARGO_BUILD_JOBS=1` for the Clippy,
//! enumeration and contract-test children it starts when the host has less memory than
//! [`LOW_MEMORY_BYTES`] and more than one CPU. An explicit `CARGO_BUILD_JOBS`
//! always wins, a host whose memory cannot be read is left alone, and hosted
//! `ci-policy` never uses this.
//!
//! One kind of child has a single large unit and is not held to one job
//! (#14201): a `covered_by` build or listing that selects only small
//! integration-test targets of `ripr`. Those programs depend on the `ripr`
//! library, so they start only once its metadata is written, and the library
//! may generate code in parallel. A host with less than 15 GiB keeps one job
//! for that child too. See
//! [`selects_only_small_integration_tests`] and RIPR-SPEC-0280 Rule 8.

use std::sync::OnceLock;

/// Below this much memory the cap applies. The uncapped whole-workspace
/// Clippy run needs more than 15 GB; 24 GiB leaves headroom above that.
pub(crate) const LOW_MEMORY_BYTES: u64 = 24 * 1024 * 1024 * 1024;
const CAPPED_JOBS: &str = "1";
const JOBS_VARIABLE: &str = "CARGO_BUILD_JOBS";

/// Packages whose `--test` targets may build above one job, with the
/// directory holding each target's root source. `xtask` is absent on purpose:
/// its integration tests build the large `xtask` binary, and no such build
/// has been measured above one job.
const SMALL_INTEGRATION_TEST_PACKAGES: &[(&str, &str)] = &[("ripr", "crates/ripr/tests")];

/// A `--test` target whose source is larger than this keeps the one-job cap,
/// and precommit says so ([`JobEnvs::size_guard_notice`]). The source is the
/// root file plus the files it mounts ([`test_program_source_bytes`]).
///
/// The limit keeps a second large unit away from the library; it is not a
/// memory bound. It was 2 MiB until the grouped `suite_*` programs, which
/// gain files daily, came within 2% of it (`suite_typescript`, 2,065,306
/// bytes on 2027-01-01). A four-job build of all eleven suites and
/// `cli_smoke` (3,214,836 bytes, the largest program) was then measured: in
/// no 2 s sample did the compilers together hold more than the library's
/// compiler alone at its peak. Nothing larger than `cli_smoke` has been
/// measured, nor several programs near the limit at once.
pub(crate) const SMALL_TEST_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

/// The widest job count measured for the small-integration-test exception.
const SMALL_TEST_JOBS_CEILING: usize = 4;

/// Below this much memory the exception does not apply. It was measured on
/// 2026-12-31 on a host reporting 15.7 GiB, where the build peaked at
/// 12.6 GiB in use with four jobs against 11.0 GiB with one (13.4 GiB with
/// four jobs a day later, when the library's compiler had grown). No
/// smaller host has been measured at either job count; one that small may
/// have room for the one-job build only, so it keeps one job. The library's
/// compiler keeps growing with the library, so measure again before
/// lowering this.
const SMALL_TEST_MIN_MEMORY_BYTES: u64 = 15 * 1024 * 1024 * 1024;

type JobEnv = (&'static str, &'static str);

/// The two environments local `precommit` gives its Cargo children.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct JobEnvs {
    /// For any child that may build two large units: one job, or nothing.
    capped: Vec<JobEnv>,
    /// For a child that builds only small integration tests beside one large
    /// unit: up to [`SMALL_TEST_JOBS_CEILING`] jobs, or nothing.
    small_tests: Vec<JobEnv>,
}

impl JobEnvs {
    /// The one-job environment, for every child without a narrower decision.
    pub(crate) fn capped(&self) -> &[JobEnv] {
        &self.capped
    }

    /// The environment for a `cargo` child with this argv. `source_bytes`
    /// reads the size of a repository-relative file, or `None`.
    pub(crate) fn for_cargo_args(
        &self,
        args: &[String],
        source_bytes: &dyn Fn(&str) -> Option<u64>,
    ) -> &[JobEnv] {
        if selects_only_small_integration_tests(args, source_bytes) {
            &self.small_tests
        } else {
            &self.capped
        }
    }

    /// What to tell the user when the size guard alone keeps this child at
    /// the capped job count: the argv selects only integration tests, this
    /// host would give small ones more jobs, and one program is over
    /// [`SMALL_TEST_SOURCE_BYTES`] or cannot be sized. `None` for every other
    /// child, and on a host where both environments are the same.
    pub(crate) fn size_guard_notice(
        &self,
        args: &[String],
        source_bytes: &dyn Fn(&str) -> Option<u64>,
    ) -> Option<String> {
        let (_, capped) = self.capped.first()?;
        let (_, small) = self.small_tests.first()?;
        if capped == small {
            return None;
        }
        let kept = format!(
            "keeping {JOBS_VARIABLE}={capped} instead of {small} for a covered_by build of ripr integration tests"
        );
        match small_test_selection(args, source_bytes) {
            SmallTestSelection::NotIntegrationTestsOnly | SmallTestSelection::Small => None,
            SmallTestSelection::TooLarge { source, bytes } => Some(format!(
                "{kept}: {source} is {bytes} bytes with the files it mounts, over the {SMALL_TEST_SOURCE_BYTES}-byte limit (RIPR-SPEC-0280 Rule 8)"
            )),
            SmallTestSelection::Unsized { source } => Some(format!(
                "{kept}: the size of {source} with the files it mounts could not be determined (RIPR-SPEC-0280 Rule 8)"
            )),
        }
    }
}

/// How the size guard reads one `cargo` argv.
#[derive(Debug, PartialEq, Eq)]
enum SmallTestSelection {
    /// Not a selection of integration tests alone; the guard has no say.
    NotIntegrationTestsOnly,
    /// Every selected program is sized and within the limit.
    Small,
    /// The first selected program over the limit.
    TooLarge { source: String, bytes: u64 },
    /// The first selected program whose size could not be determined: a
    /// file could not be read, or the scan met a form it does not follow.
    Unsized { source: String },
}

/// Reads an argv for the size guard. The first selected program that is too
/// large or cannot be sized is the one reported.
fn small_test_selection(
    args: &[String],
    source_bytes: &dyn Fn(&str) -> Option<u64>,
) -> SmallTestSelection {
    let Some(sources) = integration_test_only_sources(args) else {
        return SmallTestSelection::NotIntegrationTestsOnly;
    };
    for source in sources {
        match source_bytes(&source) {
            None => return SmallTestSelection::Unsized { source },
            Some(bytes) if bytes > SMALL_TEST_SOURCE_BYTES => {
                return SmallTestSelection::TooLarge { source, bytes };
            }
            Some(_) => {}
        }
    }
    SmallTestSelection::Small
}

/// The root sources of the integration tests a `cargo test` argv selects,
/// when the argv selects nothing else: exactly one package, listed in
/// [`SMALL_INTEGRATION_TEST_PACKAGES`], and one or more `--test NAME`.
///
/// Anything this does not recognize returns `None`, which keeps the cap:
/// `--lib`, `--bin`, `--bins`, `--tests`, `--benches`, `--examples`,
/// `--all-targets`, `--doc`, `--workspace`, a feature or profile flag, an
/// `--option=value` spelling, a second package, a name that is not a plain
/// identifier, and an argv with no `--test` (Cargo's default target set
/// includes the library unit tests). Positional words before `--` only
/// filter test names; words after `--` go to the test program.
fn integration_test_only_sources(args: &[String]) -> Option<Vec<String>> {
    let mut words = args.iter().map(String::as_str);
    if words.next() != Some("test") {
        return None;
    }
    let mut package = None;
    let mut tests = Vec::new();
    while let Some(word) = words.next() {
        match word {
            "--" => break,
            "-p" | "--package" => {
                if package.replace(words.next()?).is_some() {
                    return None;
                }
            }
            "--test" => tests.push(words.next()?),
            "--no-run" | "--locked" | "--offline" => {}
            word if word.is_empty() || word.starts_with('-') => return None,
            _ => {}
        }
    }
    let package = package?;
    let (_, directory) = SMALL_INTEGRATION_TEST_PACKAGES
        .iter()
        .find(|(name, _)| *name == package)?;
    let plain = |name: &&str| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && !name.starts_with('-')
    };
    if tests.is_empty() || !tests.iter().all(plain) {
        return None;
    }
    Some(
        tests
            .iter()
            .map(|name| format!("{directory}/{name}.rs"))
            .collect(),
    )
}

/// The source size of one integration-test program: its root file plus every
/// file the root mounts, one level deep. `read` returns the text of a
/// repository-relative file, or `None`.
///
/// The root is read line by line, as text. A mount is a `#[path = "…"]`
/// attribute at the start of a line, read relative to the root's directory,
/// or a `mod name;` item at the start of a line (after attributes and a
/// visibility) that no path attribute precedes, read as `name.rs` or
/// `name/mod.rs` beside the root. Text after `//` is dropped, so a literal
/// inside a string or a comment is not a mount unless it starts its line.
///
/// A mount that cannot be read, a path attribute or `mod` name this cannot
/// read, a `cfg_attr` that names `path` or does not end on its line, and a
/// line that starts with `include!` make the whole size `None`, which keeps
/// the cap. Not followed: files the
/// mounted files mount themselves, a `mod` item a macro writes, and the
/// directory an inline module gives its children.
pub(crate) fn test_program_source_bytes(
    root: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<u64> {
    let text = read(root)?;
    let directory = root.rsplit_once('/').map_or("", |(directory, _)| directory);
    let size = |relative: &str| {
        read(&format!("{directory}/{relative}")).and_then(|text| u64::try_from(text.len()).ok())
    };
    let mut total = u64::try_from(text.len()).ok()?;
    // A path attribute has been counted and its `mod` item has not been seen.
    let mut path_pending = false;
    for line in text.lines() {
        let mut rest = line.split_once("//").map_or(line, |(code, _)| code).trim();
        if rest.starts_with("include!") {
            return None;
        }
        // A conditional path may sit on a later line of the attribute.
        if rest.starts_with("#[cfg_attr") && (rest.contains("path") || !rest.contains(']')) {
            return None;
        }
        while let Some((attribute, after)) = rest
            .strip_prefix("#[")
            .and_then(|attribute| attribute.split_once(']'))
        {
            let attribute = attribute.trim();
            if let Some(value) = attribute.strip_prefix("path") {
                let literal = value.trim_start().strip_prefix('=')?.trim();
                total = total.saturating_add(size(literal.strip_prefix('"')?.strip_suffix('"')?)?);
                path_pending = true;
            } else if attribute.starts_with("cfg_attr") && attribute.contains("path") {
                return None;
            }
            rest = after.trim_start();
        }
        if rest.is_empty() || rest.starts_with("#[") {
            continue;
        }
        for item in rest.split_inclusive(';') {
            let Some(item) = item.trim().strip_suffix(';') else {
                continue;
            };
            let item = match item.strip_prefix("pub") {
                Some(scoped) if scoped.starts_with('(') => {
                    scoped.split_once(')').map_or(item, |(_, item)| item)
                }
                Some(public) => public,
                None => item,
            };
            let Some(name) = item.trim_start().strip_prefix("mod ").map(str::trim) else {
                continue;
            };
            // An inline module mounts nothing by itself.
            if name.contains('{') {
                continue;
            }
            // A raw identifier or a comment inside the item is not read.
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            if std::mem::take(&mut path_pending) {
                continue;
            }
            let file = size(&format!("{name}.rs"));
            total = total.saturating_add(file.or_else(|| size(&format!("{name}/mod.rs")))?);
        }
        path_pending = false;
    }
    Some(total)
}

/// Whether a `cargo` argv builds only small integration-test programs beside
/// their package's library, so that no second large unit can run next to it.
/// True only when [`integration_test_only_sources`] recognizes the argv and
/// `source_bytes` gives every selected root a size no larger than
/// [`SMALL_TEST_SOURCE_BYTES`].
pub(crate) fn selects_only_small_integration_tests(
    args: &[String],
    source_bytes: &dyn Fn(&str) -> Option<u64>,
) -> bool {
    small_test_selection(args, source_bytes) == SmallTestSelection::Small
}

/// The job count for the small-integration-test exception on a host with
/// this many CPUs: Cargo's own default, held to the measured ceiling.
fn small_test_jobs(cpus: usize) -> &'static str {
    match cpus.min(SMALL_TEST_JOBS_CEILING) {
        0 | 1 => "1",
        2 => "2",
        3 => "3",
        _ => "4",
    }
}

/// Both environments for this host. Empty when the cap does not apply.
pub(crate) fn job_envs(
    explicit_jobs: bool,
    memory_bytes: Option<u64>,
    cpus: Option<usize>,
) -> JobEnvs {
    match (capped_jobs(explicit_jobs, memory_bytes, cpus), cpus) {
        (Some(jobs), Some(cpus)) => {
            let roomy = memory_bytes.is_some_and(|bytes| bytes >= SMALL_TEST_MIN_MEMORY_BYTES);
            let small = if roomy { small_test_jobs(cpus) } else { jobs };
            JobEnvs {
                capped: vec![(JOBS_VARIABLE, jobs)],
                small_tests: vec![(JOBS_VARIABLE, small)],
            }
        }
        _ => JobEnvs::default(),
    }
}

/// The job count to impose, or `None` to leave Cargo's own choice.
fn capped_jobs(
    explicit_jobs: bool,
    memory_bytes: Option<u64>,
    cpus: Option<usize>,
) -> Option<&'static str> {
    let constrained = memory_bytes.is_some_and(|bytes| bytes < LOW_MEMORY_BYTES);
    let parallel = cpus.is_some_and(|count| count > 1);
    (!explicit_jobs && constrained && parallel).then_some(CAPPED_JOBS)
}

/// `MemTotal` from `/proc/meminfo` text, in bytes.
#[cfg(any(not(target_os = "windows"), test))]
fn meminfo_total_bytes(text: &str) -> Option<u64> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let mut words = line.split_whitespace();
    let kibibytes = words.next()?.parse::<u64>().ok()?;
    (words.next() == Some("kB")).then(|| kibibytes.saturating_mul(1024))
}

/// A cgroup memory limit file's value in bytes. `max` means no limit.
#[cfg(any(not(target_os = "windows"), test))]
fn cgroup_limit_bytes(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok()
}

/// The memory-limit files that bound this process, from `/proc/self/cgroup`
/// text: its own cgroup and every ancestor up to the root, for cgroup v2
/// (`0::<path>`) and for a v1 hierarchy carrying the `memory` controller. A
/// nested child limit below an unlimited root is therefore seen. Without a
/// readable membership, the two root files.
#[cfg(any(not(target_os = "windows"), test))]
fn cgroup_limit_files(membership: Option<&str>) -> Vec<String> {
    let Some(text) = membership else {
        return vec![
            "/sys/fs/cgroup/memory.max".to_string(),
            "/sys/fs/cgroup/memory/memory.limit_in_bytes".to_string(),
        ];
    };
    let mut files = Vec::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(id), Some(controllers), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (base, file) = if id == "0" && controllers.is_empty() {
            ("/sys/fs/cgroup", "memory.max")
        } else if controllers.split(',').any(|name| name == "memory") {
            ("/sys/fs/cgroup/memory", "memory.limit_in_bytes")
        } else {
            continue;
        };
        let mut ancestor = path.trim_end_matches('/');
        loop {
            files.push(format!("{base}{ancestor}/{file}"));
            match ancestor.rfind('/') {
                Some(cut) => ancestor = &ancestor[..cut],
                None => break,
            }
        }
    }
    files
}

/// The smallest of `MemTotal` and every readable cgroup limit on this
/// process's membership path, read through `read`.
#[cfg(any(not(target_os = "windows"), test))]
fn smallest_memory_bound(read: &dyn Fn(&str) -> Option<String>) -> Option<u64> {
    let membership = read("/proc/self/cgroup");
    let limits = cgroup_limit_files(membership.as_deref())
        .into_iter()
        .filter_map(|file| read(&file).and_then(|text| cgroup_limit_bytes(&text)));
    read("/proc/meminfo")
        .and_then(|text| meminfo_total_bytes(&text))
        .into_iter()
        .chain(limits)
        .min()
}

/// Timeout for a single Windows host-memory probe subprocess.
#[cfg(target_os = "windows")]
const WINDOWS_MEMORY_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowsMemoryUnit {
    Bytes,
    Kibibytes,
}

/// Parse a single positive integer memory reading from a Windows memory query.
/// Strips a leading UTF-8 BOM (`\u{FEFF}`) that older Windows PowerShell
/// configurations may prepend to stdout.
#[cfg(any(target_os = "windows", test))]
fn parse_windows_memory(text: &str, unit: WindowsMemoryUnit) -> Option<u64> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let value = text.trim().parse::<u64>().ok()?;
    if value == 0 {
        return None;
    }
    match unit {
        WindowsMemoryUnit::Bytes => Some(value),
        WindowsMemoryUnit::Kibibytes => value.checked_mul(1024),
    }
}

/// .NET GC heap-limit variables that constrain only the `pwsh` probe's CLR heap
/// rather than native 64-bit Cargo; stripped from the probe child environment.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_PROBE_REMOVED_ENVS: [&str; 4] = [
    "DOTNET_GCHeapHardLimit",
    "DOTNET_GCHeapHardLimitPercent",
    "COMPlus_GCHeapHardLimit",
    "COMPlus_GCHeapHardLimitPercent",
];

/// Query Windows host memory without `unsafe` FFI by trying bounded PowerShell
/// probes in order:
/// 1. 64-bit `pwsh` `.NET` `GC.GetGCMemoryInfo().TotalAvailableMemoryBytes` (bytes;
///    respects Windows Job Object memory limits as well as physical RAM; skipped
///    when `pwsh` is a 32-bit process so 4 GiB WOW64 virtual-address clamping
///    cannot produce a false low-memory cap),
/// 2. Windows PowerShell 5.1 `Microsoft.VisualBasic.Devices.ComputerInfo.TotalPhysicalMemory`
///    (bytes; uses `GlobalMemoryStatusEx` without WMI/CIM),
/// 3. Windows PowerShell 5.1 `Win32_OperatingSystem.TotalVisibleMemorySize` (KiB).
#[cfg(any(target_os = "windows", test))]
fn windows_memory_bytes_with(
    run_probe: &dyn Fn(&str, &[&str]) -> Option<String>,
    windows_powershell_path: &str,
) -> Option<u64> {
    let probes: [(&str, &[&str], WindowsMemoryUnit); 3] = [
        (
            "pwsh",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "if ([Environment]::Is64BitProcess) { [GC]::GetGCMemoryInfo().TotalAvailableMemoryBytes }",
            ],
            WindowsMemoryUnit::Bytes,
        ),
        (
            windows_powershell_path,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName Microsoft.VisualBasic; ([Microsoft.VisualBasic.Devices.ComputerInfo]::new()).TotalPhysicalMemory",
            ],
            WindowsMemoryUnit::Bytes,
        ),
        (
            windows_powershell_path,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-CimInstance -ClassName Win32_OperatingSystem).TotalVisibleMemorySize",
            ],
            WindowsMemoryUnit::Kibibytes,
        ),
    ];
    for (program, args, unit) in probes {
        if let Some(bytes) =
            run_probe(program, args).and_then(|output| parse_windows_memory(&output, unit))
        {
            return Some(bytes);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_powershell_executable() -> String {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let candidate = std::path::PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    "powershell.exe".to_string()
}

/// Run a leaf Windows memory-query command without wrapping it in a fresh
/// nested Windows Job Object. Creating an inner job (as `OwnedProcess::spawn`
/// does for process-tree cleanup) masks an outer runner Job Object memory limit
/// from CoreCLR's `QueryInformationJobObject(NULL, ...)` inside
/// `GC.GetGCMemoryInfo().TotalAvailableMemoryBytes`.
#[cfg(target_os = "windows")]
fn run_windows_memory_probe(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for var in WINDOWS_PROBE_REMOVED_ENVS {
        command.env_remove(var);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).ok().map(|_| buf)
    });
    let deadline = Instant::now() + WINDOWS_MEMORY_PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if !status.is_some_and(|s| s.success()) {
        return None;
    }
    let bytes = reader.join().ok().flatten()?;
    String::from_utf8(bytes).ok()
}

#[cfg(target_os = "windows")]
fn detect_host_memory_bytes() -> Option<u64> {
    let powershell = windows_powershell_executable();
    windows_memory_bytes_with(&run_windows_memory_probe, &powershell)
}

#[cfg(not(target_os = "windows"))]
fn detect_host_memory_bytes() -> Option<u64> {
    smallest_memory_bound(&|path| std::fs::read_to_string(path).ok())
}

/// The smallest memory bound this process can see on Linux (`/proc/meminfo`
/// and cgroup limits) or Windows (`.NET` / PowerShell memory query), or
/// `None` on other platforms or when nothing is readable.
pub(crate) fn host_memory_bytes() -> Option<u64> {
    static MEMORY_BYTES: OnceLock<Option<u64>> = OnceLock::new();
    *MEMORY_BYTES.get_or_init(detect_host_memory_bytes)
}

/// Environments for the Cargo children of a local `precommit`: empty, or the
/// job caps. Decided once per process and announced on stderr when it applies.
pub(crate) fn local_precommit_job_envs() -> &'static JobEnvs {
    static ENVS: OnceLock<JobEnvs> = OnceLock::new();
    ENVS.get_or_init(|| {
        let memory = host_memory_bytes();
        let cpus = std::thread::available_parallelism()
            .ok()
            .map(std::num::NonZeroUsize::get);
        let explicit = std::env::var_os(JOBS_VARIABLE).is_some();
        let envs = job_envs(explicit, memory, cpus);
        if let (Some((_, jobs)), Some((_, small))) = (envs.capped.first(), envs.small_tests.first())
        {
            let exception = if small == jobs {
                String::new()
            } else {
                format!(
                    ", or {small} for a covered_by build or listing of only small ripr integration tests"
                )
            };
            eprintln!(
                "precommit: host memory is below 24 GiB; running cargo with {JOBS_VARIABLE}={jobs}{exception} (set {JOBS_VARIABLE} to override)"
            );
        }
        envs
    })
}

/// Environment for a Cargo child of a local `precommit` that may build two
/// large units: empty, or the one-job cap.
pub(crate) fn local_precommit_envs() -> &'static [(&'static str, &'static str)] {
    local_precommit_job_envs().capped()
}

#[cfg(test)]
mod tests {
    use super::{
        JobEnvs, LOW_MEMORY_BYTES, SMALL_TEST_MIN_MEMORY_BYTES, SMALL_TEST_SOURCE_BYTES,
        WINDOWS_PROBE_REMOVED_ENVS, WindowsMemoryUnit, capped_jobs, cgroup_limit_bytes,
        integration_test_only_sources, job_envs, meminfo_total_bytes, parse_windows_memory,
        selects_only_small_integration_tests, smallest_memory_bound, test_program_source_bytes,
        windows_memory_bytes_with,
    };
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn bound(files: &[(&str, String)]) -> Option<u64> {
        let files = files
            .iter()
            .map(|(path, text)| (path.to_string(), text.clone()))
            .collect::<BTreeMap<_, _>>();
        smallest_memory_bound(&|path| files.get(path).cloned())
    }

    /// #14417 review: the operative limit can sit on a nested cgroup below an
    /// unlimited root, or on an ancestor of this process's own cgroup. Both
    /// are found for cgroup v2 and v1; a sibling's limit is not.
    #[test]
    fn nested_and_ancestor_cgroup_limits_bound_memory() {
        let meminfo = (
            "/proc/meminfo",
            format!("MemTotal: {} kB\n", 64 * GIB / 1024),
        );
        let fifteen = (15 * GIB).to_string();
        let v2 = ("/proc/self/cgroup", "0::/outer/job\n".to_string());
        assert_eq!(
            bound(&[
                meminfo.clone(),
                v2.clone(),
                ("/sys/fs/cgroup/memory.max", "max\n".to_string()),
                ("/sys/fs/cgroup/outer/job/memory.max", fifteen.clone()),
            ]),
            Some(15 * GIB),
            "v2 child limited, root unlimited"
        );
        assert_eq!(
            bound(&[
                meminfo.clone(),
                v2.clone(),
                ("/sys/fs/cgroup/outer/memory.max", fifteen.clone()),
                ("/sys/fs/cgroup/outer/job/memory.max", "max\n".to_string()),
            ]),
            Some(15 * GIB),
            "v2 parent limited"
        );
        let v1 = (
            "/proc/self/cgroup",
            "9:pids:/a\n4:memory:/a/b\n0::/\n".to_string(),
        );
        assert_eq!(
            bound(&[
                meminfo.clone(),
                v1.clone(),
                (
                    "/sys/fs/cgroup/memory/memory.limit_in_bytes",
                    "9223372036854771712\n".to_string()
                ),
                (
                    "/sys/fs/cgroup/memory/a/b/memory.limit_in_bytes",
                    fifteen.clone()
                ),
            ]),
            Some(15 * GIB),
            "v1 child limited, root unlimited"
        );
        assert_eq!(
            bound(&[
                meminfo.clone(),
                v1.clone(),
                (
                    "/sys/fs/cgroup/memory/a/memory.limit_in_bytes",
                    fifteen.clone()
                ),
            ]),
            Some(15 * GIB),
            "v1 parent limited"
        );
        assert_eq!(
            bound(&[
                meminfo.clone(),
                v2.clone(),
                ("/sys/fs/cgroup/other/memory.max", fifteen.clone()),
            ]),
            Some(64 * GIB),
            "a sibling cgroup's limit does not apply"
        );
        assert_eq!(
            bound(&[meminfo.clone(), ("/sys/fs/cgroup/memory.max", fifteen),]),
            Some(15 * GIB),
            "no readable membership: the root file still counts"
        );
        assert_eq!(bound(&[]), None, "nothing readable");
    }

    /// #13705: the cap applies only to a readable, constrained, parallel host
    /// with no explicit job count.
    #[test]
    fn job_cap_applies_only_to_a_constrained_parallel_host_without_an_explicit_count() {
        let small = Some(16 * 1024 * 1024 * 1024);
        assert_eq!(capped_jobs(false, small, Some(4)), Some("1"));
        assert_eq!(
            capped_jobs(false, Some(LOW_MEMORY_BYTES - 1), Some(2)),
            Some("1")
        );

        assert_eq!(
            capped_jobs(true, small, Some(4)),
            None,
            "explicit count wins"
        );
        assert_eq!(
            capped_jobs(false, Some(LOW_MEMORY_BYTES), Some(4)),
            None,
            "boundary"
        );
        assert_eq!(capped_jobs(false, None, Some(4)), None, "unreadable memory");
        assert_eq!(capped_jobs(false, small, Some(1)), None, "already one job");
        assert_eq!(
            capped_jobs(false, small, None),
            None,
            "unreadable CPU count"
        );
    }

    fn argv(command: &str) -> Vec<String> {
        command.split_whitespace().map(str::to_owned).collect()
    }

    /// #14201: only an argv that selects nothing but `--test` targets of
    /// `ripr` is recognized; every other shape keeps the one-job cap.
    #[test]
    fn only_integration_test_selections_of_ripr_are_recognized() -> Result<(), String> {
        let combined = argv("test --no-run -p ripr --test mcp_stdio --test npm_consumer");
        assert_eq!(
            integration_test_only_sources(&combined),
            Some(vec![
                "crates/ripr/tests/mcp_stdio.rs".to_string(),
                "crates/ripr/tests/npm_consumer.rs".to_string(),
            ])
        );
        for recognized in [
            "test -p ripr --test mcp_stdio --no-run",
            "test --package ripr --test mcp_stdio --locked --offline",
            // A positional word filters test names; it does not change the build.
            "test -p ripr --test mcp_stdio some_filter -- --list",
            // Words after `--` go to the test program, whatever they are.
            "test -p ripr --test mcp_stdio -- --lib --ignored",
        ] {
            let sources = integration_test_only_sources(&argv(recognized))
                .ok_or_else(|| format!("not recognized: {recognized}"))?;
            assert_eq!(sources, ["crates/ripr/tests/mcp_stdio.rs"], "{recognized}");
        }
        for kept in [
            // Could build the `ripr` library unit tests.
            "test -p ripr",
            "test -p ripr some_filter",
            "test -p ripr --lib",
            "test -p ripr --lib --test mcp_stdio",
            "test -p ripr --tests",
            "test -p ripr --all-targets",
            "test -p ripr --test mcp_stdio --all-targets",
            "test -p ripr --test mcp_stdio --bins",
            "test -p ripr --test mcp_stdio --bin ripr",
            "test -p ripr --test mcp_stdio --benches",
            "test -p ripr --test mcp_stdio --examples",
            "test -p ripr --test mcp_stdio --doc",
            "test --doc -p ripr",
            // Another package, or more than one.
            "test -p xtask --test file_policy_packet_acceptance",
            "test -p xtask --bin xtask --test file_policy_packet_acceptance",
            "test -p ripr -p xtask --test mcp_stdio",
            "test -p xtask -p ripr --test mcp_stdio",
            "test -p ripr --workspace --test mcp_stdio",
            "test --test mcp_stdio",
            // Spellings and flags this does not read.
            "test --package=ripr --test mcp_stdio",
            "test -pripr --test mcp_stdio",
            "test -p ripr --test=mcp_stdio",
            "test -p ripr --test mcp_stdio --features x",
            "test -p ripr --test mcp_stdio --release",
            "test -p ripr --test mcp_stdio --profile test",
            "test -p ripr --test mcp_stdio -j 8",
            "test -p ripr --test mcp_stdio --manifest-path Cargo.toml",
            // A name that is a pattern, a path or missing.
            "test -p ripr --test mcp_*",
            "test -p ripr --test ../../../xtask/src/main",
            "test -p ripr --test --no-run",
            "test -p ripr --test",
            "test -p",
            // Not `cargo test`.
            "clippy -p ripr --test mcp_stdio",
            "build -p ripr --test mcp_stdio",
            "",
        ] {
            assert_eq!(
                integration_test_only_sources(&argv(kept)),
                None,
                "must keep the cap: {kept:?}"
            );
        }
        Ok(())
    }

    /// #14201: a test program is sized with the files its root mounts, so a
    /// small root over large members is not small, and a mount that cannot
    /// be read gives no size at all.
    #[test]
    fn a_test_program_is_sized_with_the_files_its_root_mounts() {
        let files = |root: &'static str| {
            move |path: &str| match path {
                "crates/ripr/tests/suite.rs" => Some(root.to_string()),
                "crates/ripr/tests/one.rs" => Some("1".repeat(10)),
                "crates/ripr/tests/support/two.rs" => Some("2".repeat(200)),
                "crates/ripr/tests/common/mod.rs" => Some("3".repeat(3000)),
                "crates/ripr/tests/../src/shared.rs" => Some("4".repeat(40_000)),
                _ => None,
            }
        };
        let sized = |root: &'static str| {
            test_program_source_bytes("crates/ripr/tests/suite.rs", &files(root))
                .and_then(|total| usize::try_from(total).ok())
                .map(|total| total - root.len())
        };
        assert_eq!(sized("fn alone() {}\n"), Some(0));
        assert_eq!(sized("#[path = \"one.rs\"]\nmod first;\n"), Some(10));
        assert_eq!(sized("#[path = \"one.rs\"] mod first;\n"), Some(10));
        assert_eq!(
            sized("#[cfg(unix)]\n#[path=\"support/two.rs\"]\n\npub(crate) mod second;\n"),
            Some(200)
        );
        assert_eq!(sized("mod one;\npub mod common;\n"), Some(3010));
        assert_eq!(sized("#[cfg(test)] mod one;\n"), Some(10));
        assert_eq!(
            sized("#[path = \"../src/shared.rs\"]\nmod shared;\nmod one;\n"),
            Some(40_010)
        );
        // Inline modules and comments mount nothing.
        assert_eq!(
            sized("mod inline {\n    fn f() {}\n}\n// mod absent;\n"),
            Some(0)
        );
        // A mount that cannot be read, or a path attribute this cannot read.
        assert_eq!(sized("mod absent;\n"), None);
        assert_eq!(sized("#[path = \"absent.rs\"]\nmod one;\n"), None);
        assert_eq!(sized("#[path(\"one.rs\")]\nmod one;\n"), None);
        assert_eq!(
            sized("#[cfg_attr(unix, path = \"one.rs\")]\nmod one;\n"),
            None
        );
        assert_eq!(sized("include!(\"one.rs\");\n"), None);
        assert_eq!(
            sized("#[cfg_attr(\n    unix,\n    path = \"one.rs\"\n)]\nmod common;\n"),
            None
        );
        assert_eq!(sized("mod r#one;\n"), None);
        // Attributes between the path and its item, and a trailing comment.
        assert_eq!(
            sized("#[path = \"one.rs\"]\n#[cfg(unix)]\nmod absent;\n"),
            Some(10)
        );
        assert_eq!(sized("mod one; // helpers\n"), Some(10));
        assert_eq!(sized("mod one; mod common;\n"), Some(3010));
        assert_eq!(
            sized("#[path = \"one.rs\"] mod first;\nmod common;\n"),
            Some(3010)
        );
        // A literal inside a string is not a mount unless it starts its line.
        assert_eq!(
            sized("    \"#[path = \\\"absent.rs\\\"]\\npub mod absent;\\n\",\n"),
            Some(0)
        );
        assert_eq!(
            sized("    write(path, \"pub mod absent;\\n\")?;\n"),
            Some(0)
        );
        assert_eq!(
            test_program_source_bytes("crates/ripr/tests/absent.rs", &files("")),
            None
        );
    }

    /// #14201: on the real tree, the nine targets RIPR-SPEC-0280 Rule 8 was
    /// first measured with are sized and small, and `cli_smoke` and the
    /// grouped `suite_*` programs are sized. A scan that tripped on a string
    /// literal in one of them would put the whole combined build back to one
    /// job. The growing programs are not held to the limit here: passing it
    /// costs a slower local build and a notice, not a red test.
    #[test]
    fn the_measured_targets_are_sized_on_the_real_tree() -> Result<(), String> {
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("xtask has no parent directory")?;
        let read = |path: &str| std::fs::read_to_string(repository.join(path)).ok();
        let sized = |name: &str| {
            test_program_source_bytes(&format!("crates/ripr/tests/{name}.rs"), &read)
                .ok_or_else(|| format!("{name} has no size"))
        };
        for name in [
            "causal_delta_fixture",
            "cross_crate_reach",
            "kani_report_cli",
            "mcp_stdio",
            "npm_consumer",
            "portable_consumer_packet",
            "related_window_near_owner",
            "starter_examples",
            "uncertain_delivery_helper",
        ] {
            let bytes = sized(name)?;
            assert!(bytes <= SMALL_TEST_SOURCE_BYTES, "{name}: {bytes}");
        }
        let root_only = read("crates/ripr/tests/mcp_stdio.rs").map_or(0, |text| text.len());
        assert!(
            sized("mcp_stdio")? > u64::try_from(root_only).map_err(|error| error.to_string())?,
            "the files mcp_stdio mounts are counted"
        );
        for name in ["cli_smoke", "suite_c", "suite_typescript"] {
            let root = read(&format!("crates/ripr/tests/{name}.rs")).map_or(0, |text| text.len());
            assert!(
                sized(name)? > u64::try_from(root).map_err(|error| error.to_string())?,
                "the files {name} mounts are counted"
            );
        }
        Ok(())
    }

    /// #14201: a recognized selection is small only when every root source is
    /// readable and within the size limit.
    #[test]
    fn a_large_or_unreadable_integration_test_keeps_the_cap() {
        let args = argv("test --no-run -p ripr --test mcp_stdio --test grown");
        let sizes = |grown: Option<u64>| {
            move |path: &str| match path {
                "crates/ripr/tests/mcp_stdio.rs" => Some(430_416),
                "crates/ripr/tests/grown.rs" => grown,
                _ => None,
            }
        };
        assert!(selects_only_small_integration_tests(
            &args,
            &sizes(Some(SMALL_TEST_SOURCE_BYTES))
        ));
        assert!(
            !selects_only_small_integration_tests(&args, &sizes(Some(SMALL_TEST_SOURCE_BYTES + 1))),
            "one large target keeps the cap for the whole build"
        );
        assert!(
            !selects_only_small_integration_tests(&args, &sizes(None)),
            "an unreadable source keeps the cap"
        );
        assert!(
            !selects_only_small_integration_tests(&argv("test -p ripr --lib"), &|_| Some(1)),
            "size is consulted only for a recognized selection"
        );
    }

    /// #14201: when the size guard alone keeps a build of integration tests
    /// at one job, the notice names the program, its size and the limit. It
    /// is silent for a small selection, for a child the guard has no say
    /// over, and on a host where no child gets more than the capped count.
    #[test]
    fn the_size_guard_says_which_program_kept_one_job() {
        let args = argv("test --no-run -p ripr --test mcp_stdio --test grown");
        let sizes = |grown: Option<u64>| {
            move |path: &str| match path {
                "crates/ripr/tests/mcp_stdio.rs" => Some(430_416),
                "crates/ripr/tests/grown.rs" => grown,
                _ => None,
            }
        };
        let roomy = job_envs(false, Some(SMALL_TEST_MIN_MEMORY_BYTES), Some(4));
        let over = SMALL_TEST_SOURCE_BYTES + 1;
        assert_eq!(
            roomy.size_guard_notice(&args, &sizes(Some(over))),
            Some(format!(
                "keeping CARGO_BUILD_JOBS=1 instead of 4 for a covered_by build of ripr integration tests: crates/ripr/tests/grown.rs is {over} bytes with the files it mounts, over the {SMALL_TEST_SOURCE_BYTES}-byte limit (RIPR-SPEC-0280 Rule 8)"
            ))
        );
        assert_eq!(
            roomy.size_guard_notice(&args, &sizes(None)),
            Some(
                "keeping CARGO_BUILD_JOBS=1 instead of 4 for a covered_by build of ripr integration tests: the size of crates/ripr/tests/grown.rs with the files it mounts could not be determined (RIPR-SPEC-0280 Rule 8)"
                    .to_string()
            )
        );
        // The notice and the environment agree: silent exactly when the
        // child gets the wider count, or when the guard is not the reason.
        assert_eq!(
            roomy.size_guard_notice(&args, &sizes(Some(SMALL_TEST_SOURCE_BYTES))),
            None
        );
        assert_eq!(
            roomy.for_cargo_args(&args, &sizes(Some(SMALL_TEST_SOURCE_BYTES))),
            [("CARGO_BUILD_JOBS", "4")]
        );
        assert_eq!(
            roomy.for_cargo_args(&args, &sizes(Some(over))),
            [("CARGO_BUILD_JOBS", "1")]
        );
        for other in [
            "test -p ripr --lib --test grown",
            "test -p xtask --test grown",
            "clippy -p ripr",
        ] {
            assert_eq!(
                roomy.size_guard_notice(&argv(other), &sizes(Some(over))),
                None,
                "{other}"
            );
        }
        // No wider count on this host, so nothing was lost to the guard.
        for same in [
            job_envs(false, Some(SMALL_TEST_MIN_MEMORY_BYTES - 1), Some(4)),
            job_envs(false, Some(LOW_MEMORY_BYTES), Some(4)),
            job_envs(true, Some(SMALL_TEST_MIN_MEMORY_BYTES), Some(4)),
            job_envs(false, None, Some(4)),
        ] {
            assert_eq!(same.size_guard_notice(&args, &sizes(Some(over))), None);
        }
    }

    /// #14201: the two environments follow the cap decision together, and the
    /// exception never exceeds the CPU count or the measured four jobs.
    #[test]
    fn job_envs_pair_the_cap_with_a_bounded_small_test_count() {
        let small = Some(15 * GIB);
        let small_source = |_: &str| Some(1_u64);
        let tests_only = argv("test --no-run -p ripr --test mcp_stdio --test npm_consumer");
        let with_lib = argv("test --no-run -p ripr --lib --test mcp_stdio");
        let xtask = argv("test --no-run -p xtask --bin xtask --test one");
        for (cpus, expected) in [(2, "2"), (3, "3"), (4, "4"), (16, "4")] {
            let envs = job_envs(false, small, Some(cpus));
            assert_eq!(envs.capped(), [("CARGO_BUILD_JOBS", "1")], "{cpus} CPUs");
            assert_eq!(
                envs.for_cargo_args(&tests_only, &small_source),
                [("CARGO_BUILD_JOBS", expected)],
                "{cpus} CPUs"
            );
            for capped in [&with_lib, &xtask] {
                assert_eq!(
                    envs.for_cargo_args(capped, &small_source),
                    [("CARGO_BUILD_JOBS", "1")],
                    "{cpus} CPUs: {capped:?}"
                );
            }
            assert_eq!(
                envs.for_cargo_args(&tests_only, &|_| None),
                [("CARGO_BUILD_JOBS", "1")],
                "unreadable sources keep one job"
            );
        }
        // Under the memory the exception was measured with, the same argv
        // keeps one job: the one-job build may be the only one that fits.
        for (memory, expected) in [
            (SMALL_TEST_MIN_MEMORY_BYTES - 1, "1"),
            (8 * GIB, "1"),
            // 12 GiB was the first floor. The four-job build now peaks above
            // 12.6 GiB in use, which leaves such a host no room.
            (12 * GIB, "1"),
            (14 * GIB, "1"),
            (SMALL_TEST_MIN_MEMORY_BYTES, "4"),
            // `MemTotal` of the host the floor was measured on (15.7 GiB).
            (16_473_216 * 1024, "4"),
        ] {
            let envs = job_envs(false, Some(memory), Some(4));
            assert_eq!(envs.capped(), [("CARGO_BUILD_JOBS", "1")], "{memory}");
            assert_eq!(
                envs.for_cargo_args(&tests_only, &small_source),
                [("CARGO_BUILD_JOBS", expected)],
                "{memory} bytes"
            );
        }
        // No cap, no exception: nothing is imposed for any argv.
        for unconstrained in [
            job_envs(true, small, Some(4)),
            job_envs(false, Some(LOW_MEMORY_BYTES), Some(4)),
            job_envs(false, None, Some(4)),
            job_envs(false, small, Some(1)),
            job_envs(false, small, None),
        ] {
            assert_eq!(unconstrained, JobEnvs::default());
            assert!(unconstrained.capped().is_empty());
            assert!(
                unconstrained
                    .for_cargo_args(&tests_only, &small_source)
                    .is_empty()
            );
            assert!(
                unconstrained
                    .for_cargo_args(&with_lib, &small_source)
                    .is_empty()
            );
        }
    }

    #[test]
    fn memory_sources_parse_only_their_exact_shapes() {
        let meminfo = "MemFree:  1 kB\nMemTotal:       16472084 kB\nMemAvailable: 2 kB\n";
        assert_eq!(meminfo_total_bytes(meminfo), Some(16_472_084 * 1024));
        assert_eq!(meminfo_total_bytes("MemTotal: 12 MB\n"), None);
        assert_eq!(meminfo_total_bytes("MemTotal: many kB\n"), None);
        assert_eq!(meminfo_total_bytes("MemFree: 1 kB\n"), None);

        assert_eq!(cgroup_limit_bytes("16106127360\n"), Some(16_106_127_360));
        assert_eq!(cgroup_limit_bytes("max\n"), None);
        assert_eq!(cgroup_limit_bytes(""), None);
    }

    #[test]
    fn windows_memory_parsers_accept_only_positive_integers() {
        assert_eq!(
            parse_windows_memory("272315080704\r\n", WindowsMemoryUnit::Bytes),
            Some(272_315_080_704)
        );
        assert_eq!(
            parse_windows_memory("17179869184\n", WindowsMemoryUnit::Bytes),
            Some(16 * GIB)
        );
        assert_eq!(
            parse_windows_memory("\u{FEFF}17179869184\r\n", WindowsMemoryUnit::Bytes),
            Some(16 * GIB)
        );
        assert_eq!(
            parse_windows_memory("16777216\r\n", WindowsMemoryUnit::Kibibytes),
            Some(16 * GIB)
        );
        assert_eq!(
            parse_windows_memory("\u{FEFF}16777216\r\n", WindowsMemoryUnit::Kibibytes),
            Some(16 * GIB)
        );

        for bad in [
            "",
            "   \r\n",
            "0\r\n",
            "-1",
            "16.5",
            "16 GB",
            "warn\n17179869184\n",
        ] {
            assert_eq!(
                parse_windows_memory(bad, WindowsMemoryUnit::Bytes),
                None,
                "bytes should reject {bad:?}"
            );
            assert_eq!(
                parse_windows_memory(bad, WindowsMemoryUnit::Kibibytes),
                None,
                "kibibytes should reject {bad:?}"
            );
        }
        assert_eq!(
            parse_windows_memory(&u64::MAX.to_string(), WindowsMemoryUnit::Kibibytes),
            None,
            "kibibytes overflow must reject instead of saturating"
        );
    }

    #[test]
    fn windows_memory_probe_falls_back_through_powershell_and_caps_low_memory_hosts() {
        const PS51: &str = "powershell.exe";

        let calls = RefCell::new(Vec::new());
        let low = windows_memory_bytes_with(
            &|program, args| {
                calls.borrow_mut().push((
                    program.to_string(),
                    args.last().copied().unwrap_or_default().to_string(),
                ));
                (program == "pwsh").then(|| format!("{}\r\n", 16 * GIB))
            },
            PS51,
        );
        assert_eq!(low, Some(16 * GIB));
        assert_eq!(calls.borrow().len(), 1, "primary pwsh stops fallback chain");
        assert!(
            calls.borrow()[0]
                .1
                .contains("[Environment]::Is64BitProcess"),
            "pwsh probe must guard against 32-bit WOW64 virtual-address clamping"
        );
        for var in [
            "DOTNET_GCHeapHardLimit",
            "DOTNET_GCHeapHardLimitPercent",
            "COMPlus_GCHeapHardLimit",
            "COMPlus_GCHeapHardLimitPercent",
        ] {
            assert!(
                WINDOWS_PROBE_REMOVED_ENVS.contains(&var),
                "probe environment must strip {var}"
            );
        }
        assert_eq!(capped_jobs(false, low, Some(4)), Some("1"));
        assert_eq!(capped_jobs(true, low, Some(4)), None);

        // 32-bit pwsh emits empty stdout and must fall through to ComputerInfo.
        let wow64_fallback = windows_memory_bytes_with(
            &|program, args| {
                if program == "pwsh" {
                    Some(String::new())
                } else if program == PS51
                    && args.last().is_some_and(|cmd| cmd.contains("ComputerInfo"))
                {
                    Some(format!("{}\r\n", 64 * GIB))
                } else {
                    None
                }
            },
            PS51,
        );
        assert_eq!(wow64_fallback, Some(64 * GIB));
        assert_eq!(capped_jobs(false, wow64_fallback, Some(16)), None);

        let high = windows_memory_bytes_with(
            &|program, _| (program == "pwsh").then(|| format!("{}\r\n", 256 * GIB)),
            PS51,
        );
        assert_eq!(high, Some(256 * GIB));
        assert_eq!(capped_jobs(false, high, Some(32)), None);

        let computer_info = windows_memory_bytes_with(
            &|program, args| {
                if program == PS51 && args.last().is_some_and(|cmd| cmd.contains("ComputerInfo")) {
                    Some(format!("{}\r\n", 16 * GIB))
                } else {
                    None
                }
            },
            PS51,
        );
        assert_eq!(computer_info, Some(16 * GIB));
        assert_eq!(capped_jobs(false, computer_info, Some(4)), Some("1"));

        let cim_fallback = windows_memory_bytes_with(
            &|program, args| {
                if program == "pwsh" {
                    Some("not-a-number\r\n".to_string())
                } else if program == PS51
                    && args
                        .last()
                        .is_some_and(|cmd| cmd.contains("Win32_OperatingSystem"))
                {
                    Some(format!("{}\r\n", 16 * GIB / 1024))
                } else {
                    None
                }
            },
            PS51,
        );
        assert_eq!(cim_fallback, Some(16 * GIB));

        let unreadable = windows_memory_bytes_with(&|_, _| None, PS51);
        assert_eq!(unreadable, None);
        assert_eq!(capped_jobs(false, unreadable, Some(4)), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn native_windows_host_memory_bytes_detects_physical_memory() -> Result<(), String> {
        let first = super::host_memory_bytes();
        let second = super::host_memory_bytes();
        assert_eq!(first, second, "cached host memory must be stable");
        let bytes = first.ok_or_else(|| {
            "native Windows host memory probe should return a positive byte count".to_string()
        })?;
        assert!(
            bytes >= 512 * 1024 * 1024,
            "detected Windows memory {bytes} bytes is implausibly small"
        );
        // Cross-check against Windows PowerShell 5.1 physical RAM: an effective
        // memory bound (physical RAM or Job Object limit) cannot exceed host RAM.
        let powershell = super::windows_powershell_executable();
        if let Some(physical) = super::run_windows_memory_probe(
            &powershell,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName Microsoft.VisualBasic; ([Microsoft.VisualBasic.Devices.ComputerInfo]::new()).TotalPhysicalMemory",
            ],
        )
        .and_then(|out| parse_windows_memory(&out, WindowsMemoryUnit::Bytes))
        {
            assert!(
                bytes <= physical,
                "detected Windows memory bound {bytes} exceeds physical RAM {physical}"
            );
        }
        let expected_cap = (bytes < LOW_MEMORY_BYTES).then_some("1");
        assert_eq!(capped_jobs(false, first, Some(4)), expected_cap);
        assert_eq!(capped_jobs(true, first, Some(4)), None);
        Ok(())
    }
}
