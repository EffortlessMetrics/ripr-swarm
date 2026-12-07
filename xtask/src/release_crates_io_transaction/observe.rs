//! Read-only observation of one package set on the registry (ripr#1649).
//!
//! Two independent sources must agree before a version is called absent or
//! present: the registry API and the sparse index a dependent resolves
//! through. Disagreement, any other status, or no answer is "unavailable".
//! A present version is reported by the SHA-256 of its downloaded archive.

use super::plan::{
    CratesIoTransactionRequest, PackageNode, PackageObservation, RegistryInventory,
    RegistryObservation,
};
use crate::blind_journey::sha256_hex;
use crate::run::{self, ByteCaptureBudget};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(all(test, unix))]
mod process_tests;

const API: &str = "https://crates.io/api/v1/crates";
const INDEX: &str = "https://index.crates.io";
const ARCHIVES: &str = "https://static.crates.io/crates";
const USER_AGENT: &str = "ripr-xtask-release-crates-io-transaction-observe";
const TRANSFER_ERROR: &str =
    "registry GET did not produce a complete bounded HTTP observation; response details withheld";
const READ_BUDGET: ByteCaptureBudget = ByteCaptureBudget {
    timeout: Duration::from_secs(125),
    stdout_bytes: 32 * 1024 * 1024,
    stderr_bytes: 16 * 1024,
};

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

pub(crate) trait RegistryRead {
    /// GET one https URL. `Err` means no HTTP answer was obtained.
    fn get(&mut self, url: &str) -> Result<Response, String>;
}

/// Split transfer output that ends in the three-digit HTTP status.
pub(crate) fn split_status(stdout: &[u8]) -> Option<Response> {
    let (body, status) = stdout.split_last_chunk::<3>()?;
    let status = std::str::from_utf8(status).ok()?.parse().ok()?;
    (100..=599).contains(&status).then(|| Response {
        status,
        body: body.to_vec(),
    })
}

/// Fixed-host HTTPS GET through the existing bounded process owner. The child
/// receives only required Windows OS paths, never ambient credentials/config.
pub(crate) struct HttpsGet;

impl RegistryRead for HttpsGet {
    fn get(&mut self, url: &str) -> Result<Response, String> {
        let program = transfer_program()?;
        let cwd = std::env::current_dir().map_err(|_error| TRANSFER_ERROR)?;
        get_with(&program, &cwd, url, READ_BUDGET)
    }
}

pub(super) fn transfer_program() -> Result<PathBuf, String> {
    let search = std::env::var_os("PATH").ok_or(TRANSFER_ERROR)?;
    let filename = format!("curl{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&search)
        .map(|directory| directory.join(&filename))
        .find(|path| path.is_file())
        .ok_or(TRANSFER_ERROR)?
        .canonicalize()
        .map_err(|_error| TRANSFER_ERROR.into())
}

fn admitted_url(url: &str) -> bool {
    [API, INDEX, ARCHIVES].into_iter().any(|base| {
        url.strip_prefix(base)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .is_some_and(|path| {
                !path.is_empty()
                    && path
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+/".contains(&byte))
                    && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
            })
    })
}

fn get_args(url: &str) -> Result<Vec<String>, String> {
    if !admitted_url(url) {
        return Err("registry GET endpoint is outside the fixed HTTPS registry paths".into());
    }
    // Disable config before all other flags. Do not follow redirects, infer
    // proxy settings, expand URL globs, retry, read netrc, or accept credentials.
    Ok([
        "--disable",
        "--silent",
        "--show-error",
        "--globoff",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "0",
        "--proxy",
        "",
        "--noproxy",
        "*",
        "--connect-timeout",
        "20",
        "--max-time",
        "120",
        "--user-agent",
        USER_AGENT,
        "--write-out",
        "%{http_code}",
        url,
    ]
    .into_iter()
    .map(str::to_string)
    .collect())
}

fn get_with(
    program: &Path,
    cwd: &Path,
    url: &str,
    budget: ByteCaptureBudget,
) -> Result<Response, String> {
    let args = get_args(url)?;
    let os_paths: Vec<(&str, String)> = {
        #[cfg(windows)]
        {
            ["SystemRoot", "WINDIR"]
                .into_iter()
                .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
                .collect()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    };
    let envs: Vec<_> = os_paths
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let output = run::capture_bytes_in_dir_with_input_clean_env_budget(
        program,
        &args,
        (cwd, None),
        &envs,
        budget,
        "release registry GET",
    )
    .map_err(|_error| TRANSFER_ERROR)?;
    if output.timed_out || !output.status.is_some_and(|status| status.success()) {
        return Err(TRANSFER_ERROR.into());
    }
    // Child stderr and response bodies never become transport diagnostics.
    split_status(&output.stdout).ok_or_else(|| TRANSFER_ERROR.into())
}

/// Sparse-index path of a crate name, which the index stores lowercase.
pub(crate) fn index_path(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

/// What one source says about one exact version.
enum Listed {
    MissingCrate,
    MissingVersion,
    Present { yanked: bool, checksum: String },
}

/// The registry distinguishes an unpublished name from an existing crate
/// without this version. A generic error envelope cannot identify either.
fn not_found(body: &[u8], package: &PackageNode) -> Option<Listed> {
    #[derive(Deserialize)]
    struct Error {
        detail: String,
    }
    #[derive(Deserialize)]
    struct Errors {
        errors: [Error; 1],
    }
    let Errors { errors: [error] } = serde_json::from_slice(body).ok()?;
    let detail = error.detail;
    let name = &package.name;
    let version = &package.version;
    if detail == format!("crate `{name}` does not exist") {
        Some(Listed::MissingCrate)
    } else if detail == format!("crate `{name}` does not have a version `{version}`") {
        Some(Listed::MissingVersion)
    } else {
        None
    }
}

fn api_says(api: &mut dyn RegistryRead, package: &PackageNode) -> Result<Listed, String> {
    let url = format!("{API}/{}/{}", package.name, package.version);
    let response = api.get(&url)?;
    match response.status {
        404 => not_found(&response.body, package).ok_or_else(|| {
            format!("GET {url} did not identify the requested crate or version as missing")
        }),
        200 => {
            let body: Value = serde_json::from_slice(&response.body)
                .map_err(|error| format!("GET {url} answered unparseable JSON: {error}"))?;
            let version = &body["version"];
            if version["crate"].as_str() != Some(&package.name)
                || version["num"].as_str() != Some(&package.version)
            {
                // The registry folds `-`/`_` and case; another spelling of
                // this name is not the requested package.
                return Err(format!("GET {url} answered another crate or version"));
            }
            match (version["yanked"].as_bool(), version["checksum"].as_str()) {
                (Some(yanked), Some(checksum)) => Ok(Listed::Present {
                    yanked,
                    checksum: checksum.to_string(),
                }),
                _ => Err(format!("GET {url} answered no yanked flag or checksum")),
            }
        }
        status => Err(format!("GET {url} answered HTTP {status}")),
    }
}

#[derive(Deserialize)]
struct IndexEntry {
    name: String,
    vers: String,
    cksum: String,
    yanked: Option<bool>,
}

fn index_says(api: &mut dyn RegistryRead, package: &PackageNode) -> Result<Listed, String> {
    let url = format!("{INDEX}/{}", index_path(&package.name));
    let response = api.get(&url)?;
    match response.status {
        // The index has no file for a crate that was never published.
        404 => return Ok(Listed::MissingCrate),
        200 => {}
        status => return Err(format!("GET {url} answered HTTP {status}")),
    }
    let text = std::str::from_utf8(&response.body)
        .map_err(|error| format!("GET {url} answered non-UTF-8: {error}"))?;
    if text.trim().is_empty() {
        return Err(format!("GET {url} answered an empty index file"));
    }
    let mut found = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let entry: IndexEntry = serde_json::from_str(line)
            .map_err(|_error| format!("GET {url} answered a malformed index entry"))?;
        if entry.name != package.name {
            return Err(format!("GET {url} answered another crate"));
        }
        if !crate::release_github_transaction::model::is_hex(&entry.cksum, 64) {
            return Err(format!("GET {url} answered an invalid package checksum"));
        }
        if entry.vers != package.version {
            continue;
        }
        let yanked = entry
            .yanked
            .ok_or_else(|| format!("GET {url} answered no yanked flag"))?;
        if found.replace((yanked, entry.cksum)).is_some() {
            return Err(format!("GET {url} lists {} twice", package.version));
        }
    }
    Ok(match found {
        None => Listed::MissingVersion,
        Some((yanked, checksum)) => Listed::Present { yanked, checksum },
    })
}

pub(super) fn observe_package(
    api: &mut dyn RegistryRead,
    package: &PackageNode,
) -> RegistryObservation {
    let unavailable = |reason: String| RegistryObservation::Unavailable { reason };
    let listed = match (api_says(api, package), index_says(api, package)) {
        (Err(reason), _) | (_, Err(reason)) => return unavailable(reason),
        (Ok(by_api), Ok(by_index)) => (by_api, by_index),
    };
    let (yanked, checksum) = match listed {
        (Listed::MissingCrate, Listed::MissingCrate)
        | (Listed::MissingVersion, Listed::MissingVersion) => return RegistryObservation::Absent,
        (
            Listed::Present { yanked, checksum },
            Listed::Present {
                yanked: index_yanked,
                checksum: index_checksum,
            },
        ) => {
            if checksum != index_checksum {
                return unavailable("the registry API and the index disagree on bytes".to_string());
            }
            // Yanked in either source means a dependent may not resolve it.
            (yanked || index_yanked, checksum)
        }
        _ => return unavailable("the registry API and the index disagree on presence".to_string()),
    };
    let name = &package.name;
    let url = format!("{ARCHIVES}/{name}/{name}-{}.crate", package.version);
    let downloaded_sha256 = match api.get(&url) {
        Ok(response) if response.status == 200 => {
            let sha256 = sha256_hex(&response.body);
            // Bytes that do not match what the registry itself lists were
            // not read correctly; they prove nothing about the package.
            (sha256 == checksum).then_some(sha256)
        }
        _ => None,
    };
    RegistryObservation::Present {
        yanked,
        downloaded_sha256,
    }
}

/// One fresh read of every package in the request. The attempt record is not
/// a registry fact and is always empty here; the upload side owns it.
pub(crate) fn observe(
    api: &mut dyn RegistryRead,
    request: &CratesIoTransactionRequest,
) -> RegistryInventory {
    RegistryInventory {
        // An unserializable request has no id; the empty id never matches
        // one, so the plan refuses this inventory.
        request_id: request.request_id().unwrap_or_default(),
        packages: request
            .packages
            .iter()
            .map(|package| PackageObservation {
                name: package.name.clone(),
                registry: observe_package(api, package),
            })
            .collect(),
        attempted: BTreeSet::new(),
    }
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;

    #[test]
    fn registry_get_admits_only_literal_fixed_host_paths() -> Result<(), String> {
        for url in [
            "https://crates.io/api/v1/crates/a/1.0.0+meta",
            "https://index.crates.io/ri/pr/ripr",
            "https://static.crates.io/crates/a/a-1.0.0.crate",
        ] {
            let args = get_args(url)?;
            assert_eq!(args.first().map(String::as_str), Some("--disable"));
            assert_eq!(args.last().map(String::as_str), Some(url));
            assert!(args.windows(2).any(|pair| pair == ["--proto", "=https"]));
            assert!(args.windows(2).any(|pair| pair == ["--max-redirs", "0"]));
            for forbidden in [
                "--location",
                "--location-trusted",
                "--retry",
                "--insecure",
                "--config",
                "--netrc",
                "--data",
                "--header",
            ] {
                assert!(!args.iter().any(|arg| arg == forbidden));
            }
        }
        for url in [
            "http://crates.io/api/v1/crates/a/1.0.0",
            "https://crates.io.evil/api/v1/crates/a/1.0.0",
            "https://index.crates.io@else/ri/pr/ripr",
            "https://index.crates.io/../else",
            "https://index.crates.io/%2e%2e/else",
            "https://index.crates.io/a//b",
            "https://index.crates.io/a?redirect=else",
            "https://index.crates.io/a#fragment",
            "https://index.crates.io/a\\b",
            "https://index.crates.io/{a,b}",
            "https://index.crates.io/a\nb",
            "https://index.crates.io/",
        ] {
            assert!(
                get_args(url).is_err_and(|error| error
                    == "registry GET endpoint is outside the fixed HTTPS registry paths"),
                "{url:?}"
            );
        }
        Ok(())
    }
}
