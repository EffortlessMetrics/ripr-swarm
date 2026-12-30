//! What a release executable needs from the machine it starts on (#4621,
//! #4622, #4623): its architecture, the shared libraries it loads and the
//! oldest system it accepts, read from the file's own headers. Reading a
//! binary does not run it, so any host can measure every target.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use object::pe::ImageNtHeaders64;
use object::read::elf::{FileHeader as _, ProgramHeader as _};
use object::read::macho::{LoadCommandVariant, MachHeader as _};
use object::read::pe::PeFile64;
use object::{Endianness, FileKind, elf, macho, pe};
use serde::{Deserialize, Serialize};

use crate::policy::distribution::{TargetContract, load_distribution_contract};

use super::payload::FinalNativePayloadIdentity;
use super::sha256_file;

const CLOSURE_SCHEMA_VERSION: u32 = 1;
const CLOSURE_KIND: &str = "ripr_native_runtime_closure";
pub(crate) const CLOSURE_RECEIPT_FILE: &str = "native-closure.json";

/// Libraries of the GNU C library and of GCC's unwinder, which every glibc
/// distribution installs. `libstdc++` is not among them.
const LINUX_LIBRARIES: &[&str] = &["libc.so.6", "libgcc_s.so.1", "libm.so.6"];

/// Directories whose libraries are part of macOS.
const MACOS_LIBRARY_ROOTS: &[&str] = &["/usr/lib/", "/System/Library/"];

/// Libraries that are part of Windows itself. The Visual C++ runtime
/// (`VCRUNTIME140.dll`) is a separate install, so it is not listed (#20837).
const WINDOWS_LIBRARIES: &[&str] = &[
    "advapi32.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "kernel32.dll",
    "ntdll.dll",
    "oleaut32.dll",
    "psapi.dll",
    "shell32.dll",
];
const WINDOWS_API_SET_PREFIX: &str = "api-ms-win-core-";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeClosure {
    pub(crate) format: String,
    pub(crate) architecture: String,
    /// The program loader an ELF file names.
    pub(crate) interpreter: Option<String>,
    /// Every library the loader opens, including delay-loaded ones, sorted.
    pub(crate) libraries: Vec<String>,
    /// Extra library search paths (ELF `RPATH`/`RUNPATH`, Mach-O `LC_RPATH`).
    pub(crate) search_paths: Vec<String>,
    /// The newest version needed of each ELF symbol family, such as `GLIBC`.
    pub(crate) symbol_versions: BTreeMap<String, String>,
    /// Oldest macOS release, or Windows subsystem version, the file accepts.
    pub(crate) minimum_os: Option<String>,
    pub(crate) sdk: Option<String>,
    pub(crate) subsystem: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeClosureReceipt {
    pub(crate) schema_version: u32,
    pub(crate) kind: String,
    pub(crate) version: String,
    pub(crate) target: String,
    pub(crate) source_commit: String,
    pub(crate) executable: String,
    pub(crate) executable_sha256: String,
    pub(crate) payload_aggregate_sha256: String,
    /// The platform tag whose floor the measurement was held to.
    pub(crate) wheel_platform_tag: String,
    pub(crate) closure: NativeClosure,
}

/// Measures the staged executable, refuses one that needs more than its target
/// promises, and writes the receipt next to the payload identity.
pub(crate) fn write_receipt(
    payload_dir: &Path,
    identity: &FinalNativePayloadIdentity,
    directory: &Path,
) -> Result<PathBuf, String> {
    let receipt = measure_payload(payload_dir, identity)?;
    let rendered = serde_json::to_string_pretty(&receipt)
        .map_err(|err| format!("failed to render native closure receipt: {err}"))?;
    let path = directory.join(CLOSURE_RECEIPT_FILE);
    fs::write(&path, format!("{rendered}\n"))
        .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
    Ok(path)
}

/// Measures an extracted payload again and requires the receipt beside its
/// identity to record the same result.
pub(crate) fn verify_receipt(
    payload_dir: &Path,
    identity: &FinalNativePayloadIdentity,
    identity_path: &Path,
) -> Result<NativeClosureReceipt, String> {
    let measured = measure_payload(payload_dir, identity)?;
    let path = identity_path.with_file_name(CLOSURE_RECEIPT_FILE);
    let text = fs::read_to_string(&path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let recorded: NativeClosureReceipt = serde_json::from_str(&text)
        .map_err(|err| format!("invalid native closure receipt {}: {err}", path.display()))?;
    if recorded != measured {
        return Err(format!(
            "native closure receipt {} does not describe this payload\nrecorded: {recorded:#?}\nmeasured: {measured:#?}",
            path.display()
        ));
    }
    Ok(measured)
}

fn measure_payload(
    payload_dir: &Path,
    identity: &FinalNativePayloadIdentity,
) -> Result<NativeClosureReceipt, String> {
    let contract = load_distribution_contract()?;
    let target = contract
        .target
        .iter()
        .find(|candidate| candidate.rust_target == identity.target)
        .ok_or_else(|| {
            format!(
                "target `{}` is absent from policy/distribution.toml",
                identity.target
            )
        })?;
    let path = payload_dir.join(&identity.executable);
    let executable_sha256 = sha256_file(&path)?;
    if !identity
        .files
        .iter()
        .any(|file| file.path == identity.executable && file.sha256 == executable_sha256)
    {
        return Err(format!(
            "{} is not the executable the payload identity names",
            path.display()
        ));
    }
    let bytes =
        fs::read(&path).map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let closure = measure(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
    let violations = violations(&closure, target);
    if !violations.is_empty() {
        return Err(format!(
            "{} cannot ship for `{}`:\n- {}",
            path.display(),
            target.rust_target,
            violations.join("\n- ")
        ));
    }
    Ok(NativeClosureReceipt {
        schema_version: CLOSURE_SCHEMA_VERSION,
        kind: CLOSURE_KIND.to_string(),
        version: identity.version.clone(),
        target: identity.target.clone(),
        source_commit: identity.source.commit_sha.clone(),
        executable: identity.executable.clone(),
        executable_sha256,
        payload_aggregate_sha256: identity.payload_aggregate_sha256.clone(),
        wheel_platform_tag: target.wheel_platform_tag.clone(),
        closure,
    })
}

/// Reads the closure out of an ELF, Mach-O or PE executable.
fn measure(bytes: &[u8]) -> Result<NativeClosure, String> {
    let kind = FileKind::parse(bytes).map_err(|err| format!("unknown executable: {err}"))?;
    let closure = match kind {
        FileKind::Elf64 => measure_elf(bytes),
        FileKind::MachO64 => measure_macho(bytes),
        FileKind::Pe64 => measure_pe(bytes),
        // A universal Mach-O file lands here: each target ships one
        // architecture, so its closure is not the one this contract names.
        other => return Err(format!("unsupported executable format {other:?}")),
    };
    let mut closure = closure.map_err(|err| format!("unreadable {kind:?} executable: {err}"))?;
    closure.libraries.sort();
    closure.libraries.dedup();
    Ok(closure)
}

fn measure_elf(bytes: &[u8]) -> object::Result<NativeClosure> {
    let header = elf::FileHeader64::<Endianness>::parse(bytes)?;
    let endian = header.endian()?;
    let mut closure = NativeClosure {
        format: "elf".to_string(),
        architecture: match header.e_machine(endian) {
            elf::EM_X86_64 => "x86_64".to_string(),
            elf::EM_AARCH64 => "aarch64".to_string(),
            other => format!("{other:?}"),
        },
        ..NativeClosure::default()
    };
    for segment in header.program_headers(endian, bytes)? {
        if let Some(interpreter) = segment.interpreter(endian, bytes)? {
            closure.interpreter = Some(lossy(interpreter));
        }
    }
    let sections = header.sections(endian, bytes)?;
    let dynamic = sections.dynamic_table(endian, bytes)?;
    for entry in &dynamic {
        match entry.tag {
            elf::DT_NEEDED => closure.libraries.push(lossy(dynamic.string(entry)?)),
            elf::DT_RPATH | elf::DT_RUNPATH => {
                closure.search_paths.push(lossy(dynamic.string(entry)?));
            }
            _ => {}
        }
    }
    // The loader refuses a file whose version needs name a newer library,
    // including needs recorded only for weak symbols.
    if let Some((mut needs, link)) = sections.gnu_verneed(endian, bytes)? {
        let strings = sections.strings(endian, bytes, link)?;
        while let Some((_, mut versions)) = needs.next()? {
            while let Some(version) = versions.next()? {
                record_symbol_version(
                    &mut closure.symbol_versions,
                    &lossy(version.name(endian, strings)?),
                );
            }
        }
    }
    Ok(closure)
}

/// Keeps the newest numeric version of a family. A need with no number, such
/// as `GLIBC_PRIVATE`, has no order, so it is kept under its own full name.
fn record_symbol_version(versions: &mut BTreeMap<String, String>, need: &str) {
    let numeric = need
        .split_once('_')
        .filter(|(_, version)| numbers(version).is_some());
    let Some((family, version)) = numeric else {
        versions.insert(need.to_string(), String::new());
        return;
    };
    let newest = versions.entry(family.to_string()).or_default();
    if numbers(version) > numbers(newest) {
        *newest = version.to_string();
    }
}

fn measure_macho(bytes: &[u8]) -> object::Result<NativeClosure> {
    let header = macho::MachHeader64::<Endianness>::parse(bytes, 0)?;
    let endian = header.endian()?;
    let mut closure = NativeClosure {
        format: "macho".to_string(),
        architecture: match header.cputype(endian) {
            macho::CPU_TYPE_X86_64 => "x86_64".to_string(),
            macho::CPU_TYPE_ARM64 => "aarch64".to_string(),
            other => format!("{other:?}"),
        },
        ..NativeClosure::default()
    };
    let mut commands = header.load_commands(endian, bytes, 0)?;
    while let Some(command) = commands.next()? {
        if let Some(library) = command.dylib()? {
            let name = command.string(endian, library.dylib.name)?;
            closure.libraries.push(lossy(name));
            continue;
        }
        match command.variant()? {
            LoadCommandVariant::Rpath(path) => {
                let path = command.string(endian, path.path)?;
                closure.search_paths.push(lossy(path));
            }
            LoadCommandVariant::VersionMin(version)
                if command.cmd() == macho::LC_VERSION_MIN_MACOSX =>
            {
                closure.minimum_os = Some(macos_version(version.version.get(endian)));
                closure.sdk = Some(macos_version(version.sdk.get(endian)));
            }
            LoadCommandVariant::BuildVersion(build, _)
                if build.platform.get(endian) == macho::PLATFORM_MACOS =>
            {
                closure.minimum_os = Some(macos_version(build.minos.get(endian)));
                closure.sdk = Some(macos_version(build.sdk.get(endian)));
            }
            _ => {}
        }
    }
    Ok(closure)
}

fn measure_pe(bytes: &[u8]) -> object::Result<NativeClosure> {
    let file = PeFile64::parse(bytes)?;
    let headers: &ImageNtHeaders64 = file.nt_headers();
    let optional = &headers.optional_header;
    let mut closure = NativeClosure {
        format: "pe".to_string(),
        architecture: match headers.file_header.machine.get(object::LittleEndian) {
            pe::IMAGE_FILE_MACHINE_AMD64 => "x86_64".to_string(),
            other => format!("{other:?}"),
        },
        minimum_os: Some(format!(
            "{}.{}",
            optional.major_subsystem_version.get(object::LittleEndian),
            optional.minor_subsystem_version.get(object::LittleEndian)
        )),
        subsystem: Some(match optional.subsystem.get(object::LittleEndian) {
            pe::IMAGE_SUBSYSTEM_WINDOWS_CUI => "console".to_string(),
            other => format!("{other:?}"),
        }),
        ..NativeClosure::default()
    };
    if let Some(imports) = file.import_table()? {
        let mut descriptors = imports.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            let name = imports.name(descriptor.name.get(object::LittleEndian))?;
            closure.libraries.push(lossy(name).to_ascii_lowercase());
        }
    }
    if let Some(imports) = file.delay_load_import_table()? {
        let mut descriptors = imports.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            let name = imports.name(descriptor.dll_name_rva.get(object::LittleEndian))?;
            closure.libraries.push(lossy(name).to_ascii_lowercase());
        }
    }
    Ok(closure)
}

/// Everything in `closure` that a machine meeting `target`'s platform tag need
/// not provide.
fn violations(closure: &NativeClosure, target: &TargetContract) -> Vec<String> {
    let mut violations = Vec::new();
    let rust_target = target.rust_target.as_str();
    let architecture = rust_target.split('-').next().unwrap_or_default();
    if closure.architecture != architecture {
        violations.push(format!(
            "architecture is `{}`, expected `{architecture}`",
            closure.architecture
        ));
    }
    let (format, provided): (&str, fn(&str) -> bool) = if rust_target.ends_with("-linux-gnu") {
        ("elf", |library| {
            LINUX_LIBRARIES.contains(&library) || library.starts_with("ld-linux-")
        })
    } else if rust_target.ends_with("-apple-darwin") {
        ("macho", |library| {
            MACOS_LIBRARY_ROOTS
                .iter()
                .any(|root| library.starts_with(root))
        })
    } else {
        ("pe", |library| {
            WINDOWS_LIBRARIES.contains(&library) || library.starts_with(WINDOWS_API_SET_PREFIX)
        })
    };
    if closure.format != format {
        violations.push(format!(
            "file format is `{}`, expected `{format}`",
            closure.format
        ));
        return violations;
    }
    if closure.libraries.is_empty() {
        violations.push("names no shared library, so nothing was measured".to_string());
    }
    for library in &closure.libraries {
        if !provided(library) {
            violations.push(format!(
                "needs `{library}`, which is not an allowed system library"
            ));
        }
    }
    for path in &closure.search_paths {
        violations.push(format!("searches `{path}` for libraries"));
    }
    match format {
        "elf" => elf_floor_violations(closure, target, architecture, &mut violations),
        "macho" => {
            let floor = target
                .wheel_platform_tag
                .strip_prefix("macosx_")
                .and_then(platform_tag_version);
            check_floor(
                "macOS",
                closure.minimum_os.as_deref(),
                floor.as_deref(),
                &mut violations,
            );
        }
        _ => {
            if closure.subsystem.as_deref() != Some("console") {
                violations.push(format!(
                    "subsystem is {:?}, expected a console program",
                    closure.subsystem
                ));
            }
            // The Rust target supports Windows 10 and later.
            check_floor(
                "Windows",
                closure.minimum_os.as_deref(),
                Some("10.0"),
                &mut violations,
            );
        }
    }
    violations
}

fn elf_floor_violations(
    closure: &NativeClosure,
    target: &TargetContract,
    architecture: &str,
    violations: &mut Vec<String>,
) {
    let interpreter = match architecture {
        "x86_64" => "/lib64/ld-linux-x86-64.so.2",
        _ => "/lib/ld-linux-aarch64.so.1",
    };
    if closure.interpreter.as_deref() != Some(interpreter) {
        violations.push(format!(
            "program loader is {:?}, expected `{interpreter}`",
            closure.interpreter
        ));
    }
    let floor = target
        .wheel_platform_tag
        .strip_prefix("manylinux_")
        .and_then(platform_tag_version);
    check_floor(
        "glibc",
        closure.symbol_versions.get("GLIBC").map(String::as_str),
        floor.as_deref(),
        violations,
    );
    for (family, version) in &closure.symbol_versions {
        if version.is_empty() {
            violations.push(format!("needs `{family}`, which no version floor bounds"));
        }
    }
}

fn check_floor(
    system: &str,
    needed: Option<&str>,
    floor: Option<&str>,
    violations: &mut Vec<String>,
) {
    match (needed.and_then(numbers), floor.and_then(numbers)) {
        (Some(needed_numbers), Some(floor_numbers)) if needed_numbers <= floor_numbers => {}
        (Some(_), Some(_)) => violations.push(format!(
            "needs {system} {}, newer than the promised {}",
            needed.unwrap_or_default(),
            floor.unwrap_or_default()
        )),
        _ => violations.push(format!(
            "{system} floor is unknown: needs {needed:?}, promised {floor:?}"
        )),
    }
}

/// `2_34_x86_64` to `2.34`: the version a platform tag promises.
fn platform_tag_version(tag: &str) -> Option<String> {
    let mut parts = tag.split('_');
    Some(format!("{}.{}", parts.next()?, parts.next()?))
}

/// `2.34` to `[2, 34]`, so 2.4 sorts below 2.34. `None` unless every part is
/// a number.
fn numbers(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

fn macos_version(version: macho::Version) -> String {
    format!("{}.{}", version.major(), version.minor())
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
#[path = "native_closure_tests.rs"]
mod tests;
