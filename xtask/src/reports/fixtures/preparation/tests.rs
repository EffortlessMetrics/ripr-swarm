use super::*;

#[test]
fn locked_manifests_match_rust_gate_fixture_preparation() {
    assert_eq!(
        super::LOCKED_MANIFESTS,
        [
            "fixtures/owner_return_pin_fallible_literal/input/Cargo.toml",
            "fixtures/owner_return_pin_json_real_literal/input/Cargo.toml",
        ]
    );
}

#[test]
fn readiness_uses_the_locked_fixture_offline() {
    for manifest in super::LOCKED_MANIFESTS {
        assert_eq!(
            super::metadata_args(manifest),
            [
                "metadata",
                "--locked",
                "--offline",
                "--format-version",
                "1",
                "--manifest-path",
                manifest,
            ]
        );
    }
}

#[test]
fn missing_dependency_error_names_binding_and_repair() {
    let error = preparation_error(
        "CARGO_HOME=\"/selected cache\" RUSTUP_TOOLCHAIN=\"1.95.0\"",
        "no matching package named anyhow",
    );
    for expected in [
        "/selected cache",
        "1.95.0",
        "no matching package named anyhow",
        "cargo xtask goldens prepare",
        "locked anyhow 1.0.100",
        "serde_json 1.0.151",
        "Do not bless",
    ] {
        assert!(error.contains(expected), "missing {expected}: {error}");
    }
}

#[test]
fn preparation_rejects_unknown_arguments() -> Result<(), String> {
    let Err(error) = prepare(&["--force".into()]) else {
        return Err("unknown preparation argument was accepted".into());
    };
    assert_eq!(error, "usage: cargo xtask goldens prepare [--offline]");
    Ok(())
}

#[test]
fn repository_toolchain_is_required() -> Result<(), String> {
    assert_eq!(toolchain("[toolchain]\nchannel = '1.95.0'\n")?, "1.95.0");
    let Err(error) = toolchain("[toolchain]\ncomponents = []") else {
        return Err("missing repository toolchain channel was accepted".into());
    };
    assert_eq!(error, "rust-toolchain.toml must name toolchain.channel");
    Ok(())
}

use crate::run::{TimedOutput, capture_output_measured};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct OwnedRoot(PathBuf);

impl OwnedRoot {
    fn new() -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("ripr-preparation-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        for name in ["cargo", "rustup"] {
            std::fs::create_dir(path.join(name)).map_err(|e| e.to_string())?;
        }
        Ok(Self(path))
    }
}

impl Drop for OwnedRoot {
    fn drop(&mut self) {
        // Only this exclusively created test root; never the user's cache/store.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct RejectingDistribution {
    url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RejectingDistribution {
    fn new() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let url = format!(
            "http://{}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::clone(&requests);
        let done = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Winsock hands back accepted sockets in the
                        // listener's non-blocking mode, so the read below
                        // returned WouldBlock before the request arrived,
                        // went uncounted, and the early 503 aborted the
                        // client (os error 10053) on loaded native Windows
                        // runs (#9272). Block, bounded by the read timeout.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut request = [0; 4096];
                        if stream.read(&mut request).is_ok_and(|n| n > 0) {
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            url,
            requests,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for RejectingDistribution {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn proxy_directory() -> Result<PathBuf, String> {
    let rustup = format!("rustup{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").ok_or("PATH is required for rustup proxy controls")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(&rustup);
        if candidate.is_file() {
            let bytes = std::fs::read(candidate).map_err(|e| e.to_string())?;
            let identity = Sha256::digest(bytes);
            for name in ["cargo", "rustc"] {
                let bytes = std::fs::read(
                    directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
                )
                .map_err(|e| format!("rustup proxy control requires sibling {name}: {e}"))?;
                if Sha256::digest(bytes) != identity {
                    return Err(format!("{name} beside rustup is not its proxy"));
                }
            }
            return std::path::absolute(directory).map_err(|e| e.to_string());
        }
    }
    Err("rustup proxies are required for fixture preparation launcher controls".into())
}

fn control_environment(
    root: &OwnedRoot,
    rustup: &Path,
    directory: &Path,
    server: &RejectingDistribution,
) -> Result<Vec<(&'static str, String)>, String> {
    let inherited = std::env::var_os("PATH").ok_or("PATH required for proxy controls")?;
    let search = std::env::join_paths(
        std::iter::once(directory.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .map_err(|e| e.to_string())?
    .into_string()
    .map_err(|path| format!("control PATH must be UTF-8: {path:?}"))?;
    Ok(vec![
        ("PATH", search),
        ("NO_PROXY", "*".into()),
        ("no_proxy", "*".into()),
        (
            "CARGO_HOME",
            root.0.join("cargo").to_string_lossy().into_owned(),
        ),
        ("RUSTUP_HOME", rustup.to_string_lossy().into_owned()),
        ("RUSTUP_TOOLCHAIN", "1.95.0".into()),
        ("RUSTUP_AUTO_INSTALL", "1".into()),
        ("RUSTUP_DIST_SERVER", server.url.clone()),
        ("RUSTUP_UPDATE_ROOT", server.url.clone()),
        ("CARGO_NET_OFFLINE", "true".into()),
        ("CARGO_REGISTRIES_CRATES_IO_PROTOCOL", "sparse".into()),
    ])
}

fn invoke_proxy(
    directory: &Path,
    program: &str,
    args: &[String],
    environment: &[(&'static str, String)],
    offline: bool,
) -> Result<TimedOutput, String> {
    let environment = proxy_environment(environment, offline);
    let envs = environment
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect::<Vec<_>>();
    let executable = directory.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask parent missing")?;
    capture_output_measured(
        &path_text(&executable)?,
        args,
        Some(repo),
        &envs,
        Duration::from_secs(15),
        "fixture preparation proxy control",
    )
    .map(|r| r.output)
}

#[test]
fn preparation_child_entry() -> Result<(), String> {
    match std::env::var("RIPR_PREPARATION_CONTROL").ok().as_deref() {
        None => Ok(()),
        Some("ready") => ensure_ready(),
        Some("offline") => prepare(&["--offline".into()]),
        Some("online") => prepare(&[]),
        Some(other) => Err(format!("unknown preparation control: {other}")),
    }
}

fn invoke_child(mode: &str, environment: &[(&'static str, String)]) -> Result<TimedOutput, String> {
    let mut environment = environment.to_vec();
    environment.push(("RIPR_PREPARATION_CONTROL", mode.into()));
    let envs = environment
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect::<Vec<_>>();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask parent missing")?;
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let args = [
        "reports::fixtures::preparation::tests::preparation_child_entry",
        "--exact",
        "--nocapture",
    ]
    .map(String::from);
    capture_output_measured(
        &path_text(&executable)?,
        &args,
        Some(repo),
        &envs,
        Duration::from_secs(20),
        "production preparation control",
    )
    .map(|r| r.output)
}

#[test]
fn absent_pin_refuses_all_offline_proxies_without_installation() -> Result<(), String> {
    let _cwd = crate::acquire_test_cwd_read_guard();
    let root = OwnedRoot::new()?;
    let server = RejectingDistribution::new()?;
    let directory = proxy_directory()?;
    let environment = control_environment(&root, &root.0.join("rustup"), &directory, &server)?;
    for (program, args) in [
        ("cargo", vec!["--version".into()]),
        ("rustc", vec!["--version".into()]),
        ("cargo", super::metadata_args(super::LOCKED_MANIFESTS[0])),
        (
            "cargo",
            [
                "fetch",
                "--locked",
                "--offline",
                "--manifest-path",
                super::LOCKED_MANIFESTS[0],
            ]
            .map(String::from)
            .to_vec(),
        ),
    ] {
        let output = invoke_proxy(&directory, program, &args, &environment, true)?;
        assert!(!output.timed_out, "{program}: {}", output.stderr);
        assert_eq!(
            output.status.and_then(|s| s.code()),
            Some(1),
            "{}",
            output.stderr
        );
        assert!(
            output.stderr.contains("not installed") && output.stderr.contains("1.95.0"),
            "{}",
            output.stderr
        );
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            0,
            "offline proxy attempted distribution access"
        );
        let installed = root.0.join("rustup/toolchains");
        if installed.exists() {
            assert!(
                std::fs::read_dir(installed)
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_none()
            );
        }
    }
    let repository_pin = toolchain(include_str!("../../../../../rust-toolchain.toml"))?;
    for mode in ["ready", "offline"] {
        let output = invoke_child(mode, &environment)?;
        let detail = format!("{}{}", output.stdout, output.stderr);
        assert!(!output.timed_out);
        assert_eq!(output.status.and_then(|s| s.code()), Some(101), "{detail}");
        for expected in [
            "not installed",
            "RUSTUP_AUTO_INSTALL",
            "CARGO_HOME",
            "RUSTUP_HOME",
            &repository_pin,
        ] {
            assert!(detail.contains(expected), "missing {expected}: {detail}");
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    }
    // Sensitivity control through actual online preparation. Both distribution
    // endpoints still reject on loopback; no public download can succeed.
    let mut online = environment.clone();
    online.push(("CARGO_NET_OFFLINE", "false".into()));
    let output = invoke_child("online", &online)?;
    assert!(!output.timed_out);
    assert_eq!(output.status.and_then(|s| s.code()), Some(101));
    assert!(
        server.requests.load(Ordering::SeqCst) > 0,
        "online preparation did not reach the rejecting server: {}{}",
        output.stdout,
        output.stderr
    );
    Ok(())
}

fn seed_sparse_registry_crate(
    source: &Path,
    dest_cargo: &Path,
    name: &str,
    version: &str,
    cache_leaf: &str,
    checksum: &str,
) -> Result<(), String> {
    let index = std::fs::read_dir(source.join("registry/index"))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.join(format!(".cache/{cache_leaf}")).is_file()
                && source
                    .join("registry/cache")
                    .join(path.file_name().unwrap_or_default())
                    .join(format!("{name}-{version}.crate"))
                    .is_file()
        })
        .ok_or_else(|| {
            format!("prepare canonical fixture dependencies first: host cargo home missing {name}-{version}")
        })?;
    let id = index.file_name().ok_or("registry id missing")?;
    let archive = source
        .join("registry/cache")
        .join(id)
        .join(format!("{name}-{version}.crate"));
    let bytes = std::fs::read(&archive).map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(&bytes)) != checksum {
        return Err(format!(
            "{name}-{version} archive disagrees with locked checksum"
        ));
    }
    for (from, to) in [
        (
            archive,
            dest_cargo
                .join("registry/cache")
                .join(id)
                .join(format!("{name}-{version}.crate")),
        ),
        (
            index.join("config.json"),
            dest_cargo
                .join("registry/index")
                .join(id)
                .join("config.json"),
        ),
        (
            index.join(format!(".cache/{cache_leaf}")),
            dest_cargo
                .join("registry/index")
                .join(id)
                .join(format!(".cache/{cache_leaf}")),
        ),
    ] {
        std::fs::create_dir_all(to.parent().ok_or("seed parent missing")?)
            .map_err(|e| e.to_string())?;
        std::fs::copy(from, to).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// Seed only the registry packages named by the production preparation lockfiles.
// Cargo.lock includes the closure needed by offline metadata, including optional
// packages; copying a whole ambient registry would hide missing-dependency controls.
fn seed_locked_fixture_registry(source: &Path, destination: &Path) -> Result<(), String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask parent missing")?;
    for manifest in super::LOCKED_MANIFESTS {
        let lock = repo.join(manifest).with_file_name("Cargo.lock");
        let text = std::fs::read_to_string(&lock).map_err(|e| e.to_string())?;
        let value: toml::Value = toml::from_str(&text).map_err(|e| e.to_string())?;
        let packages = value
            .get("package")
            .and_then(toml::Value::as_array)
            .ok_or("locked packages missing")?;
        for package in packages {
            let Some(source_id) = package.get("source") else {
                continue; // The fixture's local root package has no registry archive.
            };
            if source_id.as_str() != Some("registry+https://github.com/rust-lang/crates.io-index") {
                return Err(format!("unsupported fixture lock source: {source_id}"));
            }
            let field = |key: &str| {
                package
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| format!("locked package missing {key}"))
            };
            let name = field("name")?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            {
                return Err("invalid registry crate name in fixture lock".into());
            }
            let key = name.to_ascii_lowercase();
            let leaf = match key.len() {
                1 => format!("1/{key}"),
                2 => format!("2/{key}"),
                3 => format!("3/{}/{key}", &key[..1]),
                _ => format!("{}/{}/{key}", &key[..2], &key[2..4]),
            };
            seed_sparse_registry_crate(
                source,
                destination,
                name,
                field("version")?,
                &leaf,
                field("checksum")?,
            )?;
        }
    }
    Ok(())
}

#[test]
fn seed_rejects_an_archive_that_disagrees_with_the_lock() -> Result<(), String> {
    let _cwd = crate::acquire_test_cwd_read_guard();
    let root = OwnedRoot::new()?;
    let source = home::cargo_home().map_err(|e| e.to_string())?;
    let result = seed_sparse_registry_crate(
        &source,
        &root.0.join("cargo"),
        "anyhow",
        "1.0.100",
        "an/yh/anyhow",
        &"0".repeat(64),
    );
    assert_eq!(
        result,
        Err("anyhow-1.0.100 archive disagrees with locked checksum".into())
    );
    assert!(
        !root.0.join("cargo/registry").exists(),
        "reject before copying cache bytes"
    );
    Ok(())
}

#[test]
fn installed_pin_missing_locked_dependency_refuses_then_seeded_cache_succeeds() -> Result<(), String>
{
    let _cwd = crate::acquire_test_cwd_read_guard();
    let root = OwnedRoot::new()?;
    let server = RejectingDistribution::new()?;
    let directory = proxy_directory()?;
    let rustup = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| home::home_dir().map(|p| p.join(".rustup")))
        .ok_or("installed Rustup home unavailable")?;
    let mut environment = control_environment(
        &root,
        &std::path::absolute(rustup).map_err(|e| e.to_string())?,
        &directory,
        &server,
    )?;
    // Unlike the deliberately selected older-toolchain proxy controls above,
    // this case needs the installed repository pin used by production prepare.
    let repository_pin = toolchain(include_str!("../../../../../rust-toolchain.toml"))?;
    environment.push(("RUSTUP_TOOLCHAIN", repository_pin.clone()));
    let output = invoke_proxy(
        &directory,
        "cargo",
        &super::metadata_args(super::LOCKED_MANIFESTS[0]),
        &environment,
        true,
    )?;
    assert!(!output.timed_out);
    assert!(output.status.is_some_and(|s| !s.success()));
    assert!(
        output.stderr.contains("anyhow"),
        "missing-dependency control did not reach Cargo: {}",
        output.stderr
    );
    for mode in ["ready", "offline"] {
        let output = invoke_child(mode, &environment)?;
        let detail = format!("{}{}", output.stdout, output.stderr);
        assert!(!output.timed_out);
        assert_eq!(output.status.and_then(|s| s.code()), Some(101), "{detail}");
        assert!(
            detail.contains("anyhow") && detail.contains("goldens prepare"),
            "{detail}"
        );
        if mode == "offline" {
            assert!(
                detail.contains(&format!("cargo {repository_pin}"))
                    && detail.contains(&format!("rustc {repository_pin}")),
                "version probes did not complete: {detail}"
            );
        }
    }
    let source = home::cargo_home().map_err(|e| e.to_string())?;
    seed_sparse_registry_crate(
        &source,
        &root.0.join("cargo"),
        "anyhow",
        "1.0.100",
        "an/yh/anyhow",
        "a23eb6b1614318a8071c9b2521f36b424b2c83db5eb3a0fead4a6c0809af6e61",
    )?;
    let anyhow_archive = std::fs::read_dir(source.join("registry/index"))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.join(".cache/an/yh/anyhow").is_file())
        .and_then(|index| {
            let id = index.file_name()?;
            Some(
                source
                    .join("registry/cache")
                    .join(id)
                    .join("anyhow-1.0.100.crate"),
            )
        })
        .ok_or("anyhow archive missing")?;
    let bytes = std::fs::read(&anyhow_archive).map_err(|e| e.to_string())?;
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "a23eb6b1614318a8071c9b2521f36b424b2c83db5eb3a0fead4a6c0809af6e61"
    );
    // The formerly sufficient anyhow seed must still refuse the second
    // manifest. This catches a readiness loop that checks only the first one.
    let prepared_anyhow = invoke_proxy(
        &directory,
        "cargo",
        &super::metadata_args(super::LOCKED_MANIFESTS[0]),
        &environment,
        true,
    )?;
    assert!(!prepared_anyhow.timed_out);
    assert!(
        prepared_anyhow
            .status
            .is_some_and(|status| status.success()),
        "{}",
        prepared_anyhow.stderr
    );
    let missing_json = invoke_proxy(
        &directory,
        "cargo",
        &super::metadata_args(super::LOCKED_MANIFESTS[1]),
        &environment,
        true,
    )?;
    assert!(!missing_json.timed_out);
    assert!(missing_json.status.is_some_and(|status| !status.success()));
    assert!(
        missing_json.stderr.contains("serde_json"),
        "{}",
        missing_json.stderr
    );
    for mode in ["ready", "offline"] {
        let output = invoke_child(mode, &environment)?;
        let detail = format!("{}{}", output.stdout, output.stderr);
        assert!(!output.timed_out);
        assert_eq!(
            output.status.and_then(|status| status.code()),
            Some(101),
            "{detail}"
        );
        assert!(
            detail.contains("serde_json") && detail.contains("goldens prepare"),
            "{detail}"
        );
    }
    assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    seed_locked_fixture_registry(&source, &root.0.join("cargo"))?;
    let mut online = environment.clone();
    online.push(("CARGO_NET_OFFLINE", "false".into()));
    let output = invoke_child("online", &online)?;
    assert!(!output.timed_out);
    assert_eq!(
        output.status.and_then(|s| s.code()),
        Some(0),
        "{}{}",
        output.stdout,
        output.stderr
    );
    let output = invoke_proxy(
        &directory,
        "cargo",
        &super::metadata_args(super::LOCKED_MANIFESTS[0]),
        &environment,
        true,
    )?;
    assert!(!output.timed_out);
    assert!(
        output.status.is_some_and(|s| s.success()),
        "{}",
        output.stderr
    );
    let metadata: serde_json::Value =
        serde_json::from_str(&output.stdout).map_err(|e| e.to_string())?;
    assert!(metadata["packages"].as_array().is_some_and(|packages| {
        packages
            .iter()
            .any(|p| p["name"] == "anyhow" && p["version"] == "1.0.100")
    }));
    let json_output = invoke_proxy(
        &directory,
        "cargo",
        &super::metadata_args(super::LOCKED_MANIFESTS[1]),
        &environment,
        true,
    )?;
    assert!(
        json_output.status.is_some_and(|s| s.success()),
        "{}",
        json_output.stderr
    );
    let json_metadata: serde_json::Value =
        serde_json::from_str(&json_output.stdout).map_err(|e| e.to_string())?;
    assert!(
        json_metadata["packages"]
            .as_array()
            .is_some_and(|packages| {
                packages
                    .iter()
                    .any(|p| p["name"] == "serde_json" && p["version"] == "1.0.151")
            })
    );
    for mode in ["ready", "offline"] {
        let output = invoke_child(mode, &environment)?;
        assert!(!output.timed_out);
        assert_eq!(
            output.status.and_then(|s| s.code()),
            Some(0),
            "{}{}",
            output.stdout,
            output.stderr
        );
    }
    assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn perl_variant_command_uses_dedicated_target_overlay() -> Result<(), String> {
    let _cwd_guard = crate::acquire_test_cwd_read_guard();
    let target = std::path::Path::new("owned-target");
    let expected = std::path::absolute(target).map_err(|error| error.to_string())?;
    let expected = expected
        .to_str()
        .ok_or("expected target is not UTF-8")?
        .to_owned();
    build_perl_variant_with(
        target,
        &[("CARGO_HOME", "home".into())],
        &move |program, args, envs| {
            assert_eq!(program, "cargo");
            assert_eq!(args, ["build", "-p", "ripr", "--features", "lang-perl"]);
            assert_eq!(
                envs,
                [
                    ("CARGO_HOME", "home"),
                    ("CARGO_TARGET_DIR", expected.as_str()),
                    ("CARGO_BUILD_BUILD_DIR", expected.as_str()),
                ]
            );
            Ok(())
        },
    )
}
