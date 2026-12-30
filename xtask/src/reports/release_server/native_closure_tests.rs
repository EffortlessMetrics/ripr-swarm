use super::*;
use crate::policy::distribution::{CONTRACT_PATH, parse_distribution_contract};

const LINUX: &str = "x86_64-unknown-linux-gnu";
const LINUX_ARM: &str = "aarch64-unknown-linux-gnu";
const MACOS: &str = "x86_64-apple-darwin";
const MACOS_ARM: &str = "aarch64-apple-darwin";
const WINDOWS: &str = "x86_64-pc-windows-msvc";

fn target(rust_target: &str) -> Result<TargetContract, String> {
    let contract = parse_distribution_contract(
        CONTRACT_PATH,
        include_str!("../../../../policy/distribution.toml"),
    )?;
    contract
        .target
        .into_iter()
        .find(|target| target.rust_target == rust_target)
        .ok_or_else(|| format!("{rust_target} is not a distribution target"))
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

/// What run 51667511269 measured for the 0.11.0 rehearsal archives. Windows
/// lists what the statically linked rebuild imports instead (#20837).
fn rehearsed(rust_target: &str) -> NativeClosure {
    let (os, architecture) = match rust_target {
        LINUX => ("linux", "x86_64"),
        LINUX_ARM => ("linux", "aarch64"),
        MACOS => ("macos", "x86_64"),
        MACOS_ARM => ("macos", "aarch64"),
        _ => ("windows", "x86_64"),
    };
    let base = NativeClosure {
        architecture: architecture.to_string(),
        ..NativeClosure::default()
    };
    match os {
        "linux" => NativeClosure {
            format: "elf".to_string(),
            interpreter: Some(
                if architecture == "x86_64" {
                    "/lib64/ld-linux-x86-64.so.2"
                } else {
                    "/lib/ld-linux-aarch64.so.1"
                }
                .to_string(),
            ),
            libraries: strings(LINUX_LIBRARIES),
            symbol_versions: BTreeMap::from([
                ("GCC".to_string(), "4.2.0".to_string()),
                ("GLIBC".to_string(), "2.34".to_string()),
            ]),
            ..base
        },
        "macos" => NativeClosure {
            format: "macho".to_string(),
            libraries: strings(&["/usr/lib/libSystem.B.dylib", "/usr/lib/libiconv.2.dylib"]),
            minimum_os: Some(
                if architecture == "x86_64" {
                    "10.12"
                } else {
                    "11.0"
                }
                .to_string(),
            ),
            sdk: Some("15.5".to_string()),
            ..base
        },
        _ => NativeClosure {
            format: "pe".to_string(),
            libraries: strings(&["api-ms-win-core-synch-l1-2-0.dll", "kernel32.dll"]),
            minimum_os: Some("6.0".to_string()),
            subsystem: Some("console".to_string()),
            ..base
        },
    }
}

#[test]
fn every_distribution_target_accepts_its_rehearsed_closure() -> Result<(), String> {
    let contract = parse_distribution_contract(
        CONTRACT_PATH,
        include_str!("../../../../policy/distribution.toml"),
    )?;
    assert_eq!(contract.target.len(), 5);
    for target in &contract.target {
        assert_eq!(
            violations(&rehearsed(&target.rust_target), target),
            Vec::<String>::new(),
            "{}",
            target.rust_target
        );
    }
    Ok(())
}

#[test]
fn a_closure_beyond_the_target_promise_is_refused() -> Result<(), String> {
    type Change = fn(&mut NativeClosure);
    let cases: &[(&str, Change, &str)] = &[
        (
            LINUX,
            |closure| closure.architecture = "aarch64".to_string(),
            "architecture is `aarch64`, expected `x86_64`",
        ),
        (
            LINUX,
            |closure| closure.libraries.push("libstdc++.so.6".to_string()),
            "needs `libstdc++.so.6`, which is not an allowed system library",
        ),
        (
            LINUX,
            |closure| {
                closure
                    .symbol_versions
                    .insert("GLIBC".to_string(), "2.35".to_string());
            },
            "needs glibc 2.35, newer than the promised 2.34",
        ),
        (
            LINUX,
            |closure| record_symbol_version(&mut closure.symbol_versions, "GLIBC_ABI_DT_RELR"),
            "needs `GLIBC_ABI_DT_RELR`, which no version floor bounds",
        ),
        (
            LINUX,
            |closure| closure.symbol_versions.clear(),
            "glibc floor is unknown: needs None, promised Some(\"2.34\")",
        ),
        (
            LINUX_ARM,
            |closure| closure.interpreter = Some("/lib/ld-musl-aarch64.so.1".to_string()),
            "program loader is Some(\"/lib/ld-musl-aarch64.so.1\"), expected `/lib/ld-linux-aarch64.so.1`",
        ),
        (
            LINUX,
            |closure| closure.search_paths.push("/build/lib".to_string()),
            "searches `/build/lib` for libraries",
        ),
        (
            LINUX,
            |closure| closure.libraries.clear(),
            "names no shared library, so nothing was measured",
        ),
        (
            MACOS,
            |closure| {
                closure
                    .libraries
                    .push("/opt/homebrew/lib/libzstd.1.dylib".to_string());
            },
            "needs `/opt/homebrew/lib/libzstd.1.dylib`, which is not an allowed system library",
        ),
        (
            MACOS,
            |closure| closure.libraries.push("@rpath/libzstd.dylib".to_string()),
            "needs `@rpath/libzstd.dylib`, which is not an allowed system library",
        ),
        (
            MACOS_ARM,
            |closure| closure.minimum_os = Some("15.0".to_string()),
            "needs macOS 15.0, newer than the promised 11.0",
        ),
        (
            MACOS_ARM,
            |closure| closure.minimum_os = None,
            "macOS floor is unknown: needs None, promised Some(\"11.0\")",
        ),
        (
            WINDOWS,
            |closure| closure.libraries.push("vcruntime140.dll".to_string()),
            "needs `vcruntime140.dll`, which is not an allowed system library",
        ),
        (
            WINDOWS,
            |closure| closure.subsystem = Some("windows".to_string()),
            "subsystem is Some(\"windows\"), expected a console program",
        ),
    ];
    for (rust_target, change, expected) in cases {
        let mut closure = rehearsed(rust_target);
        change(&mut closure);
        assert_eq!(
            violations(&closure, &target(rust_target)?),
            [*expected],
            "{rust_target}"
        );
    }
    Ok(())
}

#[test]
fn a_file_built_for_another_system_is_refused() -> Result<(), String> {
    assert_eq!(
        violations(&rehearsed(LINUX), &target(WINDOWS)?),
        ["file format is `elf`, expected `pe`"]
    );
    assert_eq!(
        violations(&rehearsed(MACOS_ARM), &target(MACOS)?),
        [
            "architecture is `aarch64`, expected `x86_64`",
            "needs macOS 11.0, newer than the promised 10.12",
        ]
    );
    Ok(())
}

#[test]
fn symbol_versions_compare_as_numbers() {
    let mut versions = BTreeMap::new();
    for need in ["GLIBC_2.4", "GLIBC_2.34", "GLIBC_2.9", "GCC_3.0"] {
        record_symbol_version(&mut versions, need);
    }
    assert_eq!(versions["GLIBC"], "2.34");
    assert_eq!(versions["GCC"], "3.0");
}

/// The test program is itself an executable for a distribution target, linked
/// by the platform's own linker, so it exercises the real header layout.
#[test]
#[cfg(any(
    all(target_os = "linux", target_env = "gnu"),
    target_os = "macos",
    all(windows, target_env = "msvc")
))]
fn the_running_test_program_is_measured_from_its_own_headers() -> Result<(), String> {
    let path = std::env::current_exe().map_err(|err| err.to_string())?;
    let bytes = fs::read(&path).map_err(|err| err.to_string())?;
    let closure = measure(&bytes)?;
    let (format, library) = if cfg!(windows) {
        ("pe", "kernel32.dll")
    } else if cfg!(target_os = "macos") {
        ("macho", "/usr/lib/libSystem.B.dylib")
    } else {
        ("elf", "libc.so.6")
    };
    assert_eq!(closure.format, format);
    assert_eq!(closure.architecture, std::env::consts::ARCH);
    assert!(
        closure.libraries.iter().any(|name| name == library),
        "{closure:#?}"
    );
    if cfg!(target_os = "linux") {
        assert!(closure.interpreter.is_some(), "{closure:#?}");
        assert!(
            closure.symbol_versions.contains_key("GLIBC"),
            "{closure:#?}"
        );
    } else {
        assert!(closure.minimum_os.is_some(), "{closure:#?}");
    }
    match measure(&bytes[..256]) {
        Ok(closure) => Err(format!("a cut-off header was measured: {closure:#?}")),
        Err(_) => Ok(()),
    }
}

fn put(bytes: &mut [u8], offset: usize, value: &[u8]) {
    bytes[offset..offset + value.len()].copy_from_slice(value);
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    put(bytes, offset, &value.to_le_bytes());
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    put(bytes, offset, &value.to_le_bytes());
}

/// A minimal 64-bit console PE: one import and one delay-loaded import.
fn small_pe(import: &str, delayed: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x600];
    put(&mut bytes, 0, b"MZ");
    put_u32(&mut bytes, 0x3c, 0x40);
    put(&mut bytes, 0x40, b"PE\0\0");
    put_u16(&mut bytes, 0x44, 0x8664);
    put_u16(&mut bytes, 0x46, 1); // one section
    put_u16(&mut bytes, 0x54, 240); // optional header size
    let optional = 0x58;
    put_u16(&mut bytes, optional, 0x20b);
    put_u32(&mut bytes, optional + 32, 0x1000); // section alignment
    put_u32(&mut bytes, optional + 36, 0x200); // file alignment
    put_u16(&mut bytes, optional + 48, 6); // subsystem version 6.0
    put_u16(&mut bytes, optional + 68, 3); // console
    put_u32(&mut bytes, optional + 108, 16); // data directories
    let directories = optional + 112;
    put_u32(&mut bytes, directories + 8, 0x1000);
    put_u32(&mut bytes, directories + 12, 40);
    put_u32(&mut bytes, directories + 13 * 8, 0x1100);
    put_u32(&mut bytes, directories + 13 * 8 + 4, 64);
    let section = optional + 240;
    put(&mut bytes, section, b".rdata");
    put_u32(&mut bytes, section + 8, 0x400); // virtual size
    put_u32(&mut bytes, section + 12, 0x1000); // virtual address
    put_u32(&mut bytes, section + 16, 0x400); // raw size
    put_u32(&mut bytes, section + 20, 0x200); // raw offset
    put_u32(&mut bytes, 0x200, 0x1280); // import lookup table
    put_u32(&mut bytes, 0x200 + 12, 0x1200); // library name
    put_u32(&mut bytes, 0x200 + 16, 0x1280);
    put_u32(&mut bytes, 0x300, 1); // delay descriptor uses RVAs
    put_u32(&mut bytes, 0x300 + 4, 0x1240); // library name
    put_u32(&mut bytes, 0x300 + 8, 0x1280);
    put_u32(&mut bytes, 0x300 + 12, 0x1280);
    put_u32(&mut bytes, 0x300 + 16, 0x1280);
    put(&mut bytes, 0x400, import.as_bytes());
    put(&mut bytes, 0x440, delayed.as_bytes());
    bytes
}

#[test]
fn a_windows_program_that_needs_the_visual_cpp_runtime_is_refused() -> Result<(), String> {
    let windows = target(WINDOWS)?;
    let inbox = measure(&small_pe("KERNEL32.dll", "ADVAPI32.dll"))?;
    assert_eq!(inbox.libraries, ["advapi32.dll", "kernel32.dll"]);
    assert_eq!(inbox.minimum_os.as_deref(), Some("6.0"));
    assert_eq!(violations(&inbox, &windows), Vec::<String>::new());
    // Loading late does not make the file optional on the user's machine.
    for (import, delayed) in [
        ("VCRUNTIME140.dll", "KERNEL32.dll"),
        ("KERNEL32.dll", "VCRUNTIME140.dll"),
    ] {
        assert_eq!(
            violations(&measure(&small_pe(import, delayed))?, &windows),
            ["needs `vcruntime140.dll`, which is not an allowed system library"]
        );
    }
    Ok(())
}

/// A minimal arm64 Mach-O header with one library, one search path and a
/// macOS build version.
fn small_macho(library: &str, search_path: Option<&str>, minimum: u32) -> Vec<u8> {
    let mut commands: Vec<Vec<u8>> = Vec::new();
    let mut dylib = vec![0u8; 24 + (library.len() / 8 + 1) * 8];
    put_u32(&mut dylib, 0, 0xc);
    put_u32(&mut dylib, 8, 24);
    put(&mut dylib, 24, library.as_bytes());
    commands.push(dylib);
    if let Some(path) = search_path {
        let mut rpath = vec![0u8; 16 + (path.len() / 8 + 1) * 8];
        put_u32(&mut rpath, 0, 0x8000_001c);
        put_u32(&mut rpath, 8, 12);
        put(&mut rpath, 12, path.as_bytes());
        commands.push(rpath);
    }
    let mut build = vec![0u8; 24];
    put_u32(&mut build, 0, 0x32);
    put_u32(&mut build, 8, 1);
    put_u32(&mut build, 12, minimum);
    put_u32(&mut build, 16, 0x000f_0500);
    commands.push(build);
    let mut bytes = vec![0u8; 32];
    put_u32(&mut bytes, 0, 0xfeed_facf);
    put_u32(&mut bytes, 4, 0x0100_000c);
    put_u32(&mut bytes, 12, 2);
    let count = u32::try_from(commands.len()).unwrap_or_default();
    put_u32(&mut bytes, 16, count);
    let size: usize = commands.iter().map(Vec::len).sum();
    put_u32(&mut bytes, 20, u32::try_from(size).unwrap_or_default());
    for mut command in commands {
        let length = u32::try_from(command.len()).unwrap_or_default();
        put_u32(&mut command, 4, length);
        bytes.extend(command);
    }
    bytes
}

#[test]
fn a_macos_program_that_needs_a_newer_or_modified_mac_is_refused() -> Result<(), String> {
    let macos = target(MACOS_ARM)?;
    let system = measure(&small_macho(
        "/usr/lib/libSystem.B.dylib",
        None,
        0x000b_0000,
    ))?;
    assert_eq!(system.minimum_os.as_deref(), Some("11.0"));
    assert_eq!(system.sdk.as_deref(), Some("15.5"));
    assert_eq!(violations(&system, &macos), Vec::<String>::new());
    let foreign = measure(&small_macho(
        "/opt/homebrew/lib/libzstd.1.dylib",
        Some("/opt/homebrew/lib"),
        0x000c_0300,
    ))?;
    assert_eq!(
        violations(&foreign, &macos),
        [
            "needs `/opt/homebrew/lib/libzstd.1.dylib`, which is not an allowed system library",
            "searches `/opt/homebrew/lib` for libraries",
            "needs macOS 12.3, newer than the promised 11.0",
        ]
    );
    Ok(())
}
