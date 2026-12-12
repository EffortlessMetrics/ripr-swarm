//! Raw configuration identity for the Cargo metadata harness premise.
//!
//! Keep this independent of Anyhow's stricter eligibility policy: valid Cargo
//! configuration outside that policy and malformed configuration must differ.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_CONFIG_BYTES: usize = 16 * MAX_CONFIG_BYTES;

pub(crate) fn cargo_input_identity(root: &Path) -> Option<String> {
    cargo_input_identity_with_env(root, &home::env::OS_ENV)
}

fn cargo_input_identity_with_env(root: &Path, env: &dyn home::env::Env) -> Option<String> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    // Empty environment values do not mean that Cargo has no home config:
    // its canonical resolver falls back through OS home discovery.
    let cargo_home = home::env::cargo_home_with_cwd_env(env, &root).ok()?;
    let cargo_home = if cargo_home.is_absolute() {
        cargo_home
    } else {
        // A relative HOME/USERPROFILE fallback is interpreted by Cargo at the
        // metadata command's cwd, which can differ from the RIPR caller's cwd.
        root.join(cargo_home)
    };
    // Config-relative paths are based on the home's parent. Preserve that
    // authority before resolving the home itself (which may be a symlink).
    let cargo_home_parent = cargo_home.parent().unwrap_or(&cargo_home).to_path_buf();
    let cargo_home_parent = cargo_home_parent
        .canonicalize()
        .unwrap_or(cargo_home_parent);
    let cargo_home = cargo_home.canonicalize().unwrap_or(cargo_home);
    let mut environment = std::env::vars_os()
        .filter_map(|(name, value)| {
            selected_environment_name(name.as_encoded_bytes(), cfg!(windows))
                .map(|name| (name, value.as_encoded_bytes().to_vec()))
        })
        .collect::<Vec<_>>();
    environment.sort();
    let mut identity = Vec::new();
    append(&mut identity, b"cargo-metadata-configuration-v1");
    append(
        &mut identity,
        cargo_home_parent.as_os_str().as_encoded_bytes(),
    );
    for (name, value) in environment {
        append(&mut identity, &name);
        append(&mut identity, &value);
    }
    let paths = configuration_paths(&root, Some(&cargo_home));
    append_configuration_files(&mut identity, paths)?;
    Some(crate::config::bytes_fingerprint(&identity))
}

/// Whether the Cargo configuration a plain `cargo test` run at `root` reads
/// may build for a target other than the host (#17399): `CARGO_BUILD_TARGET`
/// is set, or a `.cargo/config` / `.cargo/config.toml` in `root`, one of its
/// ancestors or the Cargo home sets `[build] target`. A configuration file
/// that cannot be read or parsed, or a home that cannot be resolved, answers
/// yes. So does a file with a top-level `include` key (#17877): Cargo merges
/// the files it names, any of which may set `[build] target`, and this
/// reader does not follow them. These are the inputs
/// [`cargo_input_identity`] binds into the seam cache key, so a
/// configuration change cannot reuse an answer it changes; an included
/// file is not among them, which is why its content is never read here.
pub(crate) fn cargo_configuration_may_select_a_target(root: &Path) -> bool {
    if std::env::var_os("CARGO_BUILD_TARGET").is_some() {
        return true;
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let Ok(cargo_home) = home::env::cargo_home_with_cwd_env(&home::env::OS_ENV, &root) else {
        return true;
    };
    let cargo_home = if cargo_home.is_absolute() {
        cargo_home
    } else {
        root.join(cargo_home)
    };
    configuration_paths(&root, Some(&cargo_home))
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name == "config" || name == "config.toml")
        })
        .any(|path| match std::fs::metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_CONFIG_BYTES as u64 => {
                std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.parse::<toml::Table>().ok())
                    .is_none_or(|config| {
                        config.contains_key("include")
                            || config
                                .get("build")
                                .is_some_and(|build| build.get("target").is_some())
                    })
            }
            _ => true,
        })
}

/// Windows preserves spelling while resolving environment names without case.
/// Normalize selected names there; Unix retains its case-sensitive contract.
fn selected_environment_name(name: &[u8], case_insensitive: bool) -> Option<Vec<u8>> {
    let name = if case_insensitive {
        name.to_ascii_uppercase()
    } else {
        name.to_vec()
    };
    (name.starts_with(b"CARGO_")
        || matches!(
            name.as_slice(),
            b"RUSTUP_HOME" | b"RUSTUP_TOOLCHAIN" | b"PATH"
        ))
    .then_some(name)
}

fn configuration_paths(root: &Path, cargo_home: Option<&Path>) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    for directory in root.ancestors() {
        for name in [
            ".cargo/config",
            ".cargo/config.toml",
            "rust-toolchain",
            "rust-toolchain.toml",
        ] {
            paths.insert(directory.join(name));
        }
    }
    if let Some(home) = cargo_home {
        paths.extend([home.join("config"), home.join("config.toml")]);
    }
    paths
}

fn append(identity: &mut Vec<u8>, bytes: &[u8]) {
    identity.extend_from_slice(&bytes.len().to_le_bytes());
    identity.extend_from_slice(bytes);
}

fn append_configuration_files(identity: &mut Vec<u8>, paths: BTreeSet<PathBuf>) -> Option<()> {
    let mut total = 0usize;
    for path in paths {
        super::super::cancellation::checkpoint().ok()?;
        append(identity, path.as_os_str().as_encoded_bytes());
        // Metadata handles regular files and symlinks to regular files. Refuse
        // device/FIFO/directory inputs before opening, so key acquisition does
        // not block outside the Cargo subprocess deadline.
        match std::fs::metadata(&path) {
            Ok(metadata) if !metadata.is_file() => return None,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                append(identity, b"absent");
                continue;
            }
            Err(_) => return None,
        }
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(_) => return None,
        };
        append(identity, b"present");
        append(
            identity,
            path.canonicalize().ok()?.as_os_str().as_encoded_bytes(),
        );
        let mut bytes = Vec::new();
        file.take((MAX_CONFIG_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX_CONFIG_BYTES {
            return None;
        }
        total = total.checked_add(bytes.len())?;
        if total > MAX_TOTAL_CONFIG_BYTES {
            return None;
        }
        append(identity, &bytes);
    }
    Some(())
}

#[cfg(test)]
mod tests;
