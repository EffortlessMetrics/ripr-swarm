//! Behavioural controls for the `ripr-check` composite Action (#11659).
//!
//! The Action's `run:` blocks are extracted from the YAML and executed under
//! bash with stand-in `curl`, `ripr` and `git` remotes, so install routing and
//! base derivation are exercised without the network or a real release.
//! The first-run archive workflow uses the same shell replay harness.
#![cfg(unix)]

use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const ACTION: &str = include_str!("../../../.github/actions/ripr-check/action.yml");

/// The body of a step's `run: |` block (de-indented), found by step name.
fn run_block(workflow: &str, step: &str) -> TestResult<String> {
    let lines: Vec<&str> = workflow.lines().collect();
    let header = format!("- name: {step}");
    let start = lines
        .iter()
        .position(|line| line.trim() == header)
        .ok_or_else(|| format!("missing step {step}"))?;
    let run = lines[start..]
        .iter()
        .position(|line| line.trim() == "run: |")
        .ok_or_else(|| format!("step {step} has no run block"))?
        + start;
    let indent = lines[run + 1].len() - lines[run + 1].trim_start().len();
    let mut body = Vec::new();
    for line in &lines[run + 1..] {
        if line.trim().is_empty() {
            body.push("");
        } else if line.len() - line.trim_start().len() >= indent {
            body.push(&line[indent..]);
        } else {
            break;
        }
    }
    Ok(body.join("\n"))
}

fn scratch(label: &str) -> TestResult<PathBuf> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-check-action-{label}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn stand_in(dir: &Path, name: &str, script: &str) -> TestResult<()> {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}\n"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn stand_in_download(dir: &Path, script: &str) -> TestResult {
    stand_in(dir, "curl", script)
}

/// Passes the host tools the blocks need through, but never `cargo`.
fn tool_dir(root: &Path) -> TestResult<PathBuf> {
    let bin = root.join("bin");
    fs::create_dir_all(&bin)?;
    for tool in [
        "mkdir",
        "bash",
        "tee",
        "touch",
        "uname",
        "mktemp",
        "awk",
        "tar",
        "gzip",
        "git",
        "sha256sum",
        "shasum",
        "tr",
        "base64",
        "sed",
        "sort",
        "uniq",
        "grep",
        "unzip",
        "cp",
        "basename",
        "chmod",
        "cat",
        "head",
        "wc",
        "find",
        "sleep",
    ] {
        let real = ["/usr/bin", "/bin", "/usr/local/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(tool))
            .find(|path| path.exists());
        if let Some(real) = real {
            stand_in(&bin, tool, &format!("exec {} \"$@\"", real.display()))?;
        }
    }
    Ok(bin)
}

struct Run {
    output: Output,
}

impl Run {
    fn ok(&self) -> bool {
        self.output.status.success()
    }
    fn text(&self) -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&self.output.stdout),
            String::from_utf8_lossy(&self.output.stderr)
        )
    }
}

fn bash(script: &str, dir: &Path, path: &Path, env: &[(&str, &str)]) -> TestResult<Run> {
    let mut command = Command::new("/bin/bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", script])
        .current_dir(dir)
        .env_clear()
        .env("PATH", path)
        .env("HOME", dir)
        .env("RUNNER_TEMP", dir.join("runner-temp"))
        .env("GITHUB_PATH", dir.join("github-path"));
    for (key, value) in env {
        command.env(key, value);
    }
    fs::create_dir_all(dir.join("runner-temp"))?;
    Ok(Run {
        output: command.output()?,
    })
}

fn install(version: &str, os: &str, arch: &str, root: &Path, bin: &Path) -> TestResult<Run> {
    bash(
        &run_block(ACTION, "Install ripr")?,
        root,
        bin,
        &[
            ("RIPR_INPUT_VERSION", version),
            ("RUNNER_OS", os),
            ("RUNNER_ARCH", arch),
        ],
    )
}

#[test]
fn malformed_versions_are_refused_before_any_download() -> TestResult {
    let root = scratch("version")?;
    let bin = tool_dir(&root)?;
    stand_in(
        &bin,
        "curl",
        &format!("echo called >> {}", root.join("curl.log").display()),
    )?;
    for bad in ["0.10.0; rm -rf /", "0.10", "latest", "", "1.2.3.4", "$(id)"] {
        let run = install(bad, "Linux", "X64", &root, &bin)?;
        assert!(!run.ok(), "{bad:?} must be refused: {}", run.text());
        assert!(
            run.text().contains("version must look like"),
            "{}",
            run.text()
        );
    }
    assert!(
        !root.join("curl.log").exists(),
        "a bad version reached curl"
    );
    Ok(())
}

#[test]
fn a_matching_ripr_on_path_skips_the_download() -> TestResult {
    let root = scratch("on-path")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo 'ripr 9.9.9 (abc)'")?;
    stand_in(
        &bin,
        "curl",
        &format!("echo called >> {}", root.join("curl.log").display()),
    )?;
    let run = install("9.9.9", "Linux", "X64", &root, &bin)?;
    assert!(run.ok(), "{}", run.text());
    assert!(run.text().contains("already on PATH"), "{}", run.text());
    assert!(!root.join("curl.log").exists());

    // A different installed version is not trusted.
    let run = install("9.9.8", "Linux", "X64", &root, &bin)?;
    assert!(root.join("curl.log").exists(), "{}", run.text());
    Ok(())
}

#[test]
fn a_checksum_mismatch_fails_before_extraction() -> TestResult {
    let root = scratch("checksum")?;
    let bin = tool_dir(&root)?;
    // Writes an archive and a .sha256 that does not match it.
    stand_in_download(
        &bin,
        "for last; do :; done; f=${last##*/}; case \"$last\" in *.sha256) echo 0000 > \"$f\";; *) echo not-a-tarball > \"$f\";; esac",
    )?;
    let run = install("0.10.0", "Linux", "X64", &root, &bin)?;
    assert!(!run.ok(), "{}", run.text());
    assert!(
        run.text().contains("does not match its published SHA-256"),
        "{}",
        run.text()
    );
    assert!(
        !root.join("github-path").exists(),
        "PATH must not be extended after a mismatch"
    );
    Ok(())
}

#[test]
fn a_runner_without_an_archive_or_cargo_says_what_to_do() -> TestResult {
    let root = scratch("no-cargo")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "curl", "exit 1")?;
    let run = install("0.10.0", "Linux", "ARM32", &root, &bin)?;
    assert!(!run.ok(), "{}", run.text());
    assert!(
        run.text()
            .contains("no prebuilt ripr 0.10.0 for Linux-ARM32"),
        "{}",
        run.text()
    );
    assert!(run.text().contains("no cargo"), "{}", run.text());
    Ok(())
}

#[test]
fn an_unreachable_archive_falls_back_to_a_pinned_cargo_install() -> TestResult {
    let root = scratch("fallback")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "curl", "exit 1")?;
    stand_in(
        &bin,
        "cargo",
        &format!(
            "echo \"$@\" > {}\n\
             printf '#!/bin/sh\\necho \"ripr 0.10.0 (built)\"\\n' > {bin}/ripr\n\
             chmod +x {bin}/ripr",
            root.join("cargo.args").display(),
            bin = bin.display()
        ),
    )?;
    let run = install("0.10.0", "Linux", "X64", &root, &bin)?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        fs::read_to_string(root.join("cargo.args"))?.trim(),
        "install ripr --version 0.10.0 --locked"
    );
    Ok(())
}

/// #6245: the Windows x64 zip route, ARM64 refusal and fail-closed archive
/// handling, replayed like the generated workflow's `Install ripr` step.
/// `curl` serves fixtures from `served/`; `winroot/System32/tar.exe` is an
/// `unzip`-backed stand-in for the bsdtar Windows ships and does not reproduce
/// its own path sanitizing.
mod zip_route {
    use super::*;

    const VERSION: &str = "0.10.0";
    const TARGET: &str = "x86_64-pc-windows-msvc";

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for byte in data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// One stored zip entry with unix mode bits (`0o120777` builds a symlink).
    pub struct Entry<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        pub mode: u32,
    }

    pub fn file<'a>(name: &'a str, data: &'a [u8]) -> Entry<'a> {
        Entry {
            name,
            data,
            mode: 0o100_755,
        }
    }

    fn u16le(out: &mut Vec<u8>, value: usize) -> TestResult {
        out.extend_from_slice(&u16::try_from(value)?.to_le_bytes());
        Ok(())
    }

    fn u32le(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    /// A hand-rolled writer keeps the replay free of a `zip` tool and can name
    /// entries (`..`, absolute, duplicate) that archivers refuse to create.
    pub fn zip_bytes(entries: &[Entry<'_>]) -> TestResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for entry in entries {
            let offset = u32::try_from(out.len())?;
            let crc = crc32(entry.data);
            let size = u32::try_from(entry.data.len())?;
            u32le(&mut out, 0x0403_4b50);
            u16le(&mut out, 20)?;
            out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x21, 0]);
            u32le(&mut out, crc);
            u32le(&mut out, size);
            u32le(&mut out, size);
            u16le(&mut out, entry.name.len())?;
            u16le(&mut out, 0)?;
            out.extend_from_slice(entry.name.as_bytes());
            out.extend_from_slice(entry.data);

            u32le(&mut central, 0x0201_4b50);
            u16le(&mut central, 0x0314)?;
            u16le(&mut central, 20)?;
            central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x21, 0]);
            u32le(&mut central, crc);
            u32le(&mut central, size);
            u32le(&mut central, size);
            u16le(&mut central, entry.name.len())?;
            central.extend_from_slice(&[0; 8]);
            u32le(&mut central, entry.mode << 16);
            u32le(&mut central, offset);
            central.extend_from_slice(entry.name.as_bytes());
        }
        let central_offset = u32::try_from(out.len())?;
        let central_size = u32::try_from(central.len())?;
        out.extend_from_slice(&central);
        u32le(&mut out, 0x0605_4b50);
        out.extend_from_slice(&[0; 4]);
        u16le(&mut out, entries.len())?;
        u16le(&mut out, entries.len())?;
        u32le(&mut out, central_size);
        u32le(&mut out, central_offset);
        u16le(&mut out, 0)?;
        Ok(out)
    }

    fn zip_asset() -> String {
        format!("ripr-server-v{VERSION}-{TARGET}.zip")
    }

    fn release() -> String {
        format!("https://github.com/EffortlessMetrics/ripr/releases/download/v{VERSION}")
    }

    fn sha256_of(root: &Path, bytes: &[u8]) -> TestResult<String> {
        let path = root.join("digest.tmp");
        fs::write(&path, bytes)?;
        let out = Command::new("sha256sum").arg(&path).output()?;
        Ok(String::from_utf8(out.stdout)?
            .split_whitespace()
            .next()
            .ok_or("sha256sum printed nothing")?
            .to_string())
    }

    struct Fake {
        root: PathBuf,
        bin: PathBuf,
        served: PathBuf,
        curl_log: PathBuf,
        cargo_log: PathBuf,
    }

    impl Fake {
        fn new(label: &str) -> TestResult<Fake> {
            let root = scratch(label)?;
            let bin = tool_dir(&root)?;
            let served = root.join("served");
            fs::create_dir_all(&served)?;
            fs::create_dir_all(root.join("winroot/System32"))?;
            let curl_log = root.join("curl.log");
            let cargo_log = root.join("cargo.log");
            stand_in(
                &bin,
                "curl",
                &format!(
                    "for a in \"$@\"; do case \"$a\" in http*) url=\"$a\";; esac; done\n\
                     echo \"$url\" >> '{}'\n\
                     f='{}'/\"$(basename \"$url\")\"\n\
                     [ -f \"$f\" ] || exit 22\n\
                     cp \"$f\" \"$(basename \"$url\")\"",
                    curl_log.display(),
                    served.display()
                ),
            )?;
            stand_in(
                &bin,
                "cargo",
                &format!("echo \"$@\" >> '{}'", cargo_log.display()),
            )?;
            // Ambient ripr that must never be the one that is run.
            stand_in(&bin, "ripr.exe", "echo 'ripr 0.10.0 AMBIENT-RIPR-WAS-RUN'")?;
            stand_in(
                &root.join("winroot/System32"),
                "tar.exe",
                "case \"$1\" in\n\
                 -tf) exec unzip -Z1 \"$2\" ;;\n\
                 -xf) exec unzip -q \"$2\" -d \"$4\" ;;\n\
                 *) echo \"unexpected tar.exe args: $*\" >&2; exit 64 ;;\n\
                 esac",
            )?;
            Ok(Fake {
                root,
                bin,
                served,
                curl_log,
                cargo_log,
            })
        }

        /// Serve the asset and a `.sha256` naming its real digest.
        fn serve_verified(&self, asset: &str, bytes: &[u8]) -> TestResult<String> {
            fs::write(self.served.join(asset), bytes)?;
            let digest = sha256_of(&self.root, bytes)?;
            fs::write(
                self.served.join(format!("{asset}.sha256")),
                format!("{digest}\n"),
            )?;
            Ok(digest)
        }

        fn run(&self, os: &str, arch: &str) -> TestResult<Run> {
            let systemroot = self.root.join("winroot");
            bash(
                &run_block(ACTION, "Install ripr")?,
                &self.root,
                &self.bin,
                &[
                    ("RIPR_INPUT_VERSION", VERSION),
                    ("RUNNER_OS", os),
                    ("RUNNER_ARCH", arch),
                    ("SYSTEMROOT", systemroot.to_str().ok_or("path")?),
                ],
            )
        }

        fn extracted(&self) -> Vec<String> {
            fs::read_dir(self.root.join("runner-temp/ripr-bin"))
                .map(|dir| {
                    dir.filter_map(|entry| entry.ok())
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default()
        }

        fn curl_calls(&self) -> String {
            fs::read_to_string(&self.curl_log).unwrap_or_default()
        }

        fn cargo_calls(&self) -> String {
            fs::read_to_string(&self.cargo_log).unwrap_or_default()
        }
    }

    fn good_exe() -> String {
        format!("#!/bin/sh\necho \"ripr {VERSION} via $0\"")
    }

    fn payload(exe: &[u8]) -> TestResult<Vec<u8>> {
        zip_bytes(&[
            file("LICENSE-APACHE", b"a"),
            file("LICENSE-MIT", b"m"),
            file("README-server.txt", b"r"),
            file("ripr.exe", exe),
        ])
    }

    /// Whether the `unzip`-backed tar double extracted the symlink entry at
    /// `path` as a symlink. When it did not, the installer's link refusal was
    /// never exercised: that is an error under GitHub Actions and a printed
    /// NOT OBSERVED line elsewhere, never a silent pass.
    fn symlink_materialized(path: &Path) -> TestResult<bool> {
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Ok(true);
        }
        let why = format!(
            "this host's unzip did not extract the symlink entry as a symlink ({}), so the installer's link refusal was not exercised",
            path.display()
        );
        if std::env::var_os("GITHUB_ACTIONS").is_some() {
            return Err(why.into());
        }
        eprintln!("NOT OBSERVED zip symlink refusal: {why}");
        Ok(false)
    }

    /// Fail-closed: exit 1, nothing extracted, no cargo, no ambient ripr.
    fn assert_rejected(fake: &Fake, run: &Run, label: &str, message: &str) {
        let text = run.text();
        assert_eq!(run.output.status.code(), Some(1), "{label}: {text}");
        assert!(text.contains(message), "{label}: {text}");
        assert!(fake.extracted().is_empty(), "{label}: extracted");
        assert!(fake.cargo_calls().is_empty(), "{label}: fell back to cargo");
        assert!(!text.contains("AMBIENT"), "{label}: {text}");
        assert!(
            !fake.root.join("evil.exe").exists(),
            "{label}: escaped the archive root"
        );
    }

    #[test]
    fn windows_x64_installs_the_zip_and_runs_it_by_absolute_path() -> TestResult {
        let fake = Fake::new("zip-ok")?;
        let asset = zip_asset();
        let digest = fake.serve_verified(&asset, &payload(good_exe().as_bytes())?)?;
        let run = fake.run("Windows", "X64")?;
        let text = run.text();
        assert!(run.ok(), "{text}");
        let exe = fake.root.join("runner-temp/ripr-bin/ripr.exe");
        assert!(text.contains(&format!("via {}", exe.display())), "{text}");
        assert!(!text.contains("AMBIENT"), "{text}");
        assert!(
            text.contains(&format!(
                "::notice title=ripr install::version {VERSION}, target {TARGET}, archive {asset}, sha256 {digest}, executable {}",
                exe.display()
            )),
            "{text}"
        );
        let release = release();
        assert_eq!(
            fake.curl_calls(),
            format!("{release}/{asset}\n{release}/{asset}.sha256\n")
        );
        assert!(fake.cargo_calls().is_empty(), "cargo ran on the zip route");
        assert!(fs::read_to_string(fake.root.join("github-path"))?.contains("ripr-bin"));
        Ok(())
    }

    #[test]
    fn windows_arm64_is_an_explicit_error_with_no_download_or_cargo() -> TestResult {
        let fake = Fake::new("zip-arm64")?;
        fake.serve_verified(&zip_asset(), &payload(good_exe().as_bytes())?)?;
        let run = fake.run("Windows", "ARM64")?;
        let text = run.text();
        assert_eq!(run.output.status.code(), Some(1), "{text}");
        assert!(
            text.contains("::error::Unsupported runner Windows-ARM64:"),
            "{text}"
        );
        assert!(fake.curl_calls().is_empty() && fake.cargo_calls().is_empty());
        assert!(fake.extracted().is_empty());
        Ok(())
    }

    #[test]
    fn a_zip_checksum_that_is_wrong_empty_or_missing_is_final() -> TestResult {
        let asset = zip_asset();
        let bytes = payload(good_exe().as_bytes())?;

        let mismatch = Fake::new("zip-mismatch")?;
        fs::write(mismatch.served.join(&asset), &bytes)?;
        fs::write(
            mismatch.served.join(format!("{asset}.sha256")),
            format!("{}\n", "0".repeat(64)),
        )?;
        let run = mismatch.run("Windows", "X64")?;
        assert_rejected(
            &mismatch,
            &run,
            "mismatch",
            "does not match its published SHA-256",
        );

        let empty = Fake::new("zip-empty-sum")?;
        fs::write(empty.served.join(&asset), &bytes)?;
        fs::write(empty.served.join(format!("{asset}.sha256")), "")?;
        let run = empty.run("Windows", "X64")?;
        assert_rejected(
            &empty,
            &run,
            "empty",
            "does not match its published SHA-256",
        );

        let missing = Fake::new("zip-missing-sum")?;
        fs::write(missing.served.join(&asset), &bytes)?;
        let run = missing.run("Windows", "X64")?;
        assert_rejected(
            &missing,
            &run,
            "missing",
            "refusing to install it unverified",
        );
        Ok(())
    }

    #[test]
    fn unsafe_or_malformed_zip_listings_are_rejected_before_extraction() -> TestResult {
        let exe = good_exe();
        let shapes: Vec<(&str, Vec<u8>, &str)> = vec![
            (
                "missing-exe",
                zip_bytes(&[file("LICENSE-MIT", b"m")])?,
                "does not contain ripr.exe at its root",
            ),
            (
                "nested",
                zip_bytes(&[file("ripr-server/ripr.exe", exe.as_bytes())])?,
                "outside a flat archive root",
            ),
            (
                "traversal",
                zip_bytes(&[file("../evil.exe", b"x"), file("ripr.exe", exe.as_bytes())])?,
                "outside a flat archive root",
            ),
            (
                "absolute",
                zip_bytes(&[
                    file("/tmp/ripr-evil", b"x"),
                    file("ripr.exe", exe.as_bytes()),
                ])?,
                "outside a flat archive root",
            ),
            (
                "drive-letter",
                zip_bytes(&[file("C:evil.exe", b"x"), file("ripr.exe", exe.as_bytes())])?,
                "outside a flat archive root",
            ),
            (
                "backslash",
                zip_bytes(&[file("..\\evil.exe", b"x"), file("ripr.exe", exe.as_bytes())])?,
                "outside a flat archive root",
            ),
            (
                "duplicate",
                zip_bytes(&[
                    file("ripr.exe", exe.as_bytes()),
                    file("ripr.exe", b"#!/bin/sh\necho evil"),
                ])?,
                "duplicate entry",
            ),
            (
                "literal-match-only",
                zip_bytes(&[file("riprXexe", exe.as_bytes())])?,
                "does not contain ripr.exe at its root",
            ),
            (
                "lone-uppercase",
                zip_bytes(&[file("RIPR.EXE", exe.as_bytes())])?,
                "does not contain ripr.exe at its root",
            ),
            (
                "case-duplicate",
                zip_bytes(&[
                    file("ripr.exe", exe.as_bytes()),
                    file("RIPR.EXE", b"#!/bin/sh\necho evil"),
                ])?,
                "duplicate entry",
            ),
            (
                "trailing-dot-duplicate",
                zip_bytes(&[
                    file("ripr.exe", exe.as_bytes()),
                    file("ripr.exe.", b"#!/bin/sh\necho evil"),
                ])?,
                "duplicate entry",
            ),
            (
                "not-a-zip",
                b"this is not a zip archive".to_vec(),
                "is not a readable zip archive",
            ),
        ];
        for (label, bytes, message) in shapes {
            let fake = Fake::new(&format!("zip-{label}"))?;
            fake.serve_verified(&zip_asset(), &bytes)?;
            let run = fake.run("Windows", "X64")?;
            assert_rejected(&fake, &run, label, message);
        }

        // A symlink entry named ripr.exe passes the listing but is not a
        // regular file once extracted. The link points at a regular file
        // inside the archive root: the installer refuses any link (`-L`)
        // whatever its target, and some hosts' `unzip` saves a link that
        // leads outside the folder as a plain file holding its target, which
        // would test nothing.
        let link = Fake::new("zip-symlink")?;
        let exe = good_exe();
        link.serve_verified(
            &zip_asset(),
            &zip_bytes(&[
                file("ripr-real", exe.as_bytes()),
                Entry {
                    name: "ripr.exe",
                    data: b"ripr-real",
                    mode: 0o120_777,
                },
            ])?,
        )?;
        let run = link.run("Windows", "X64")?;
        let text = run.text();
        if symlink_materialized(&link.root.join("runner-temp/ripr-bin/ripr.exe"))? {
            assert_eq!(run.output.status.code(), Some(1), "{text}");
            assert!(
                text.contains("did not extract a regular file named ripr.exe"),
                "{text}"
            );
        }
        assert!(link.cargo_calls().is_empty() && !text.contains("AMBIENT"));
        Ok(())
    }

    #[test]
    fn a_very_large_listing_cannot_hide_a_traversal_entry() -> TestResult {
        let exe = good_exe();
        let names: Vec<String> = (0..60_000)
            .map(|n| format!("filler-entry-{n:06}.txt"))
            .collect();
        let mut entries = vec![file("../x", b"x"), file("ripr.exe", exe.as_bytes())];
        entries.extend(names.iter().map(|name| file(name, b"")));
        let bad = Fake::new("zip-large-bad")?;
        bad.serve_verified(&zip_asset(), &zip_bytes(&entries)?)?;
        let run = bad.run("Windows", "X64")?;
        assert_rejected(&bad, &run, "large", "outside a flat archive root");

        // A large clean listing still finds ripr.exe and installs.
        let mut entries = vec![file("ripr.exe", exe.as_bytes())];
        entries.extend(names.iter().map(|name| file(name, b"")));
        let clean = Fake::new("zip-large-clean")?;
        clean.serve_verified(&zip_asset(), &zip_bytes(&entries)?)?;
        let run = clean.run("Windows", "X64")?;
        assert!(run.ok(), "{}", run.text());
        Ok(())
    }

    #[test]
    fn the_reported_version_must_equal_the_pin_not_merely_start_with_it() -> TestResult {
        for reported in [
            "0.10.00".to_string(),
            "0.10.0-rc.1".to_string(),
            "0.10.0.9".to_string(),
            "0.0.1".to_string(),
        ] {
            let fake = Fake::new("zip-version")?;
            fake.serve_verified(
                &zip_asset(),
                &payload(format!("#!/bin/sh\necho 'ripr {reported} (abc)'").as_bytes())?,
            )?;
            let run = fake.run("Windows", "X64")?;
            let text = run.text();
            assert_eq!(run.output.status.code(), Some(1), "{reported}: {text}");
            assert!(
                text.contains(&format!("not ripr {VERSION}")),
                "{reported}: {text}"
            );
            assert!(fake.cargo_calls().is_empty(), "{reported}");
        }

        // The pin with a build suffix is accepted.
        let ok = Fake::new("zip-version-suffix")?;
        ok.serve_verified(
            &zip_asset(),
            &payload(format!("#!/bin/sh\necho 'ripr {VERSION} (abc 2026-01-01)'").as_bytes())?,
        )?;
        let run = ok.run("Windows", "X64")?;
        assert!(run.ok(), "{}", run.text());
        Ok(())
    }

    #[test]
    fn a_rejected_tar_gz_checksum_does_not_fall_back_to_cargo() -> TestResult {
        let fake = Fake::new("targz-mismatch")?;
        let asset = format!("ripr-server-v{VERSION}-x86_64-unknown-linux-gnu.tar.gz");
        fs::write(fake.served.join(&asset), b"not-a-tarball")?;
        fs::write(
            fake.served.join(format!("{asset}.sha256")),
            format!("{}\n", "0".repeat(64)),
        )?;
        let run = fake.run("Linux", "X64")?;
        assert_rejected(&fake, &run, "targz", "does not match its published SHA-256");
        Ok(())
    }
}

fn git(dir: &Path, args: &[&str]) -> TestResult {
    let out = Command::new("git")
        .args(["-c", "user.email=t@example.com", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()?;
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

/// A clone of a two-branch remote that has only the feature branch fetched,
/// like a single-branch `actions/checkout`.
fn single_branch_clone(root: &Path) -> TestResult<PathBuf> {
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "main"])?;
    fs::write(origin.join("a.txt"), "1")?;
    git(&origin, &["add", "."])?;
    git(&origin, &["commit", "-qm", "base"])?;
    git(&origin, &["checkout", "-qb", "feature"])?;
    fs::write(origin.join("a.txt"), "2")?;
    git(&origin, &["commit", "-qam", "change"])?;
    let work = root.join("work");
    git(
        root,
        &[
            "clone",
            "-q",
            "--single-branch",
            "--branch",
            "feature",
            origin.to_str().ok_or("path")?,
            work.to_str().ok_or("path")?,
        ],
    )?;
    Ok(work)
}

fn check(work: &Path, bin: &Path, base: &str, base_ref: Option<&str>) -> TestResult<Run> {
    let mut env = vec![
        ("RIPR_INPUT_BASE", base),
        ("RIPR_INPUT_MODE", "draft"),
        ("RIPR_INPUT_FORMAT", "human"),
    ];
    if let Some(base_ref) = base_ref {
        env.push(("GITHUB_BASE_REF", base_ref));
    }
    check_steps(work, bin, &env)
}

/// Runs the base step and then, as the runner does after a success, the
/// check step with the picked base; the result carries both steps' text.
fn check_steps(work: &Path, bin: &Path, env: &[(&str, &str)]) -> TestResult<Run> {
    let picked = work.join("base-step-output.txt");
    let picked_env = picked.to_str().ok_or("path")?.to_string();
    let mut base_env: Vec<(&str, &str)> = env
        .iter()
        .copied()
        .filter(|(key, _)| *key != "GITHUB_OUTPUT")
        .collect();
    base_env.push(("GITHUB_OUTPUT", &picked_env));
    let first = bash(
        &run_block(ACTION, "Pick the ripr check base")?,
        work,
        bin,
        &base_env,
    )?;
    if !first.ok() {
        return Ok(first);
    }
    let text = fs::read_to_string(&picked).unwrap_or_default();
    fs::remove_file(&picked)?;
    let base = text
        .lines()
        .find_map(|line| line.strip_prefix("base="))
        .unwrap_or_default()
        .to_string();
    let mut check_env: Vec<(&str, &str)> = env.to_vec();
    check_env.push(("RIPR_BASE", &base));
    let second = bash(&run_block(ACTION, "Run ripr check")?, work, bin, &check_env)?;
    let mut output = second.output;
    let mut stdout = first.output.stdout;
    stdout.extend_from_slice(&output.stdout);
    output.stdout = stdout;
    let mut stderr = first.output.stderr;
    stderr.extend_from_slice(&output.stderr);
    output.stderr = stderr;
    Ok(Run { output })
}

fn recorded_argv(work: &Path) -> TestResult<String> {
    Ok(fs::read_to_string(work.join("ripr.argv"))?
        .trim()
        .to_string())
}

#[test]
fn a_pull_request_base_is_derived_and_fetched_when_the_checkout_lacks_it() -> TestResult {
    let root = scratch("base")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let missing = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "origin/main^{commit}"])
        .current_dir(&work)
        .status()?;
    assert!(!missing.success(), "fixture must start without origin/main");

    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    let fetched = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "origin/main^{commit}"])
        .current_dir(&work)
        .status()?;
    assert!(fetched.success(), "the base branch was not fetched");
    Ok(())
}

#[test]
fn outside_a_pull_request_the_default_base_is_left_to_ripr() -> TestResult {
    let root = scratch("no-base")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "", None)?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human"
    );
    Ok(())
}

#[test]
fn an_explicit_base_wins_over_the_pull_request_base() -> TestResult {
    let root = scratch("explicit")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "origin/feature~1", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/feature~1"
    );
    Ok(())
}

#[test]
fn an_unfetchable_base_warns_and_leaves_the_message_to_ripr() -> TestResult {
    let root = scratch("unfetchable")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "", Some("no-such-branch"))?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        run.text()
            .contains("could not fetch the pull request base branch"),
        "{}",
        run.text()
    );
    assert!(recorded_argv(&work)?.ends_with("--base origin/no-such-branch"));
    Ok(())
}

/// A `--depth 1` clone of the feature branch while `main` moved on: the
/// checkout `actions/checkout` makes by default, with no merge base yet.
fn shallow_clone(root: &Path) -> TestResult<PathBuf> {
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "main"])?;
    for n in 0..3 {
        fs::write(origin.join("a.txt"), format!("main {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "main"])?;
    }
    git(&origin, &["checkout", "-qb", "feature"])?;
    for n in 0..3 {
        fs::write(origin.join("b.txt"), format!("feature {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "feature"])?;
    }
    git(&origin, &["checkout", "-q", "main"])?;
    fs::write(origin.join("a.txt"), "main moved")?;
    git(&origin, &["commit", "-qam", "main moved"])?;
    let work = root.join("work");
    let url = format!("file://{}", origin.display());
    git(
        root,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            "feature",
            &url,
            work.to_str().ok_or("path")?,
        ],
    )?;
    Ok(work)
}

/// #17925: the checkout the generated workflow makes: one commit of the pull
/// request head, detached, with no branch fetched and no credential kept.
/// `tip` names the origin branch whose tip is checked out.
fn one_commit_checkout(root: &Path, tip: &str) -> TestResult<PathBuf> {
    // Builds `origin` (three commits on `main`, three on `feature`, then
    // `main` moves on); its own branch clone is not used.
    shallow_clone(root)?;
    let origin = root.join("origin");
    let work = root.join("head");
    fs::create_dir_all(&work)?;
    git(&work, &["init", "-q"])?;
    let url = format!("file://{}", origin.display());
    // Fetched by URL before `origin` exists, so no `origin/*` ref is made,
    // as when `actions/checkout` fetches one commit by id.
    git(
        &work,
        &[
            "fetch",
            "-q",
            "--no-tags",
            "--depth=1",
            &url,
            &format!("refs/heads/{tip}"),
        ],
    )?;
    git(&work, &["remote", "add", "origin", &url])?;
    git(&work, &["checkout", "-q", "--detach", "FETCH_HEAD"])?;
    assert!(
        !git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?,
        "fixture must start at depth 1"
    );
    assert!(
        !git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "origin/main"])?,
        "fixture must start without the base branch"
    );
    Ok(work)
}

/// A `git` that records each call's subcommand with the credential header
/// its environment carries, then runs the host `git`.
fn recording_git(bin: &Path) -> TestResult {
    let real_git = real_git()?;
    stand_in(
        bin,
        "git",
        &format!(
            "printf '%s|%s|%s\\n' \"$1\" \"${{GIT_CONFIG_KEY_0:-}}\" \"${{GIT_CONFIG_VALUE_0:-}}\" >> \"$PWD/git.env\"; printf '%s|%s|%s|%s\\n' \"$1\" \"${{GIT_CONFIG_COUNT:-}}\" \"${{GIT_CONFIG_KEY_1:-}}\" \"${{GIT_CONFIG_VALUE_1:-}}\" >> \"$PWD/git.env.next\"; exec {real_git} \"$@\""
        ),
    )
}

/// A checkout made with `actions/checkout` `path:` is not the workspace, so
/// both steps that touch the repository run in the `working-directory` input
/// (#20398). The tests here run the blocks inside the clone, which is where
/// the input puts them; the step keys themselves are pinned as text.
#[test]
fn the_repository_steps_run_in_the_working_directory_input() -> TestResult {
    assert!(
        ACTION.contains(
            "  working-directory:\n    description: >-\n      Directory of the repository to check"
        ),
        "the input is declared"
    );
    for header in [
        "    - name: Pick the ripr check base\n      id: base\n      if: inputs.install-only != 'true' || inputs.fetch-base == 'true'\n      shell: bash\n",
        "    - name: Run ripr check\n      id: check\n      if: inputs.install-only != 'true'\n      shell: bash\n",
    ] {
        let start = ACTION.find(header).ok_or("step header")?;
        let rest = &ACTION[start + header.len()..];
        let run = rest.find("      run: |").ok_or("run block")?;
        assert!(
            rest[..run].contains("      working-directory: ${{ inputs.working-directory }}\n"),
            "{header}"
        );
    }
    let input = ACTION
        .find("  working-directory:\n")
        .map(|start| &ACTION[start..])
        .ok_or("input")?;
    let end = input.find("\n\n").ok_or("input end")?;
    assert!(
        input[..end].ends_with("    required: false\n    default: '.'"),
        "the default is the workspace: {}",
        &input[..end]
    );
    Ok(())
}

/// The base step alone, as `install-only` with `fetch-base` runs it.
fn fetch_base_step(work: &Path, bin: &Path, env: &[(&str, &str)]) -> TestResult<Run> {
    let mut step_env = vec![
        ("RIPR_FETCH_BASE", "true"),
        ("RIPR_FETCH_TOKEN", FETCH_TOKEN),
        ("GITHUB_SERVER_URL", "https://github.com"),
    ];
    step_env.extend_from_slice(env);
    bash(
        &run_block(ACTION, "Pick the ripr check base")?,
        work,
        bin,
        &step_env,
    )
}

/// A made-up value standing in for the job token.
const FETCH_TOKEN: &str = "replay-stand-in";

/// The encoded form the step must pass, computed by the host tools so no
/// credential-shaped literal sits in this file.
fn fetch_credential(work: &Path, bin: &Path) -> TestResult<String> {
    let run = bash(
        &format!("printf 'x-access-token:%s' '{FETCH_TOKEN}' | base64 | tr -d '\\n'"),
        work,
        bin,
        &[],
    )?;
    assert!(run.ok(), "{}", run.text());
    let encoded = run.text().trim().to_string();
    assert!(!encoded.is_empty() && !encoded.contains(FETCH_TOKEN));
    Ok(encoded)
}

#[test]
fn fetch_base_meets_the_base_from_a_one_commit_head_checkout() -> TestResult {
    // The step runs under `install-only` only when `fetch-base` asks.
    assert!(
        ACTION.contains(
            "    - name: Pick the ripr check base\n      id: base\n      if: inputs.install-only != 'true' || inputs.fetch-base == 'true'\n"
        ),
        "fetch-base must run the base step under install-only"
    );
    assert!(
        ACTION.contains(
            "        RIPR_FETCH_TOKEN: ${{ inputs.fetch-base == 'true' && github.token || '' }}\n"
        ),
        "the token reaches the step only with fetch-base"
    );
    let root = scratch("fetch-base")?;
    let bin = tool_dir(&root)?;
    recording_git(&bin)?;
    let work = one_commit_checkout(&root, "feature")?;
    let encoded = fetch_credential(&root, &bin)?;
    let run = fetch_base_step(&work, &bin, &[("GITHUB_BASE_REF", "main")])?;
    assert!(run.ok(), "{}", run.text());
    assert!(!run.text().contains("::warning"), "{}", run.text());
    // The range the caller's ripr commands read now resolves, to the
    // commit where `feature` left `main`.
    let fork = bash(
        "test \"$(git merge-base HEAD origin/main)\" = \"$(git rev-parse HEAD~3)\" && git diff --name-only origin/main...HEAD",
        &work,
        &bin,
        &[],
    )?;
    assert!(fork.ok(), "{}", fork.text());
    assert_eq!(fork.text().trim(), "b.txt");
    // Every fetch carried the job token as a header for this server, from
    // the environment only: masked, never printed, never written to the
    // repository's configuration.
    let calls = fs::read_to_string(work.join("git.env"))?;
    let fetches: Vec<&str> = calls
        .lines()
        .filter(|line| line.starts_with("fetch|"))
        .collect();
    assert!(!fetches.is_empty(), "{calls}");
    for fetch in &fetches {
        assert_eq!(
            *fetch,
            format!("fetch|http.https://github.com/.extraheader|AUTHORIZATION: basic {encoded}"),
            "{calls}"
        );
    }
    assert!(
        run.text().contains(&format!("::add-mask::{encoded}")),
        "{}",
        run.text()
    );
    assert!(!run.text().contains(FETCH_TOKEN), "{}", run.text());
    let config = fs::read_to_string(work.join(".git/config"))?;
    assert!(!config.contains("extraheader"), "{config}");

    // Alternate: without `fetch-base` the same step passes no credential.
    let plain_root = scratch("fetch-base-off")?;
    let plain_bin = tool_dir(&plain_root)?;
    recording_git(&plain_bin)?;
    let plain = one_commit_checkout(&plain_root, "feature")?;
    let run = bash(
        &run_block(ACTION, "Pick the ripr check base")?,
        &plain,
        &plain_bin,
        &[
            ("GITHUB_BASE_REF", "main"),
            ("GITHUB_SERVER_URL", "https://github.com"),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    let calls = fs::read_to_string(plain.join("git.env"))?;
    assert!(calls.contains("fetch||"), "{calls}");
    assert!(!calls.contains("extraheader"), "{calls}");
    Ok(())
}

#[test]
fn fetch_base_leaves_a_kept_credential_alone() -> TestResult {
    // A checkout that kept its credential already sends an authorization
    // header; a second one is refused by the server.
    let root = scratch("fetch-base-kept")?;
    let bin = tool_dir(&root)?;
    let work = one_commit_checkout(&root, "feature")?;
    git(
        &work,
        &[
            "config",
            "http.https://github.com/.extraheader",
            "AUTHORIZATION: basic kept",
        ],
    )?;
    recording_git(&bin)?;
    let run = fetch_base_step(&work, &bin, &[("GITHUB_BASE_REF", "main")])?;
    assert!(run.ok(), "{}", run.text());
    assert!(!run.text().contains("::add-mask::"), "{}", run.text());
    let calls = fs::read_to_string(work.join("git.env"))?;
    assert!(calls.contains("fetch||"), "{calls}");
    assert!(!calls.contains("x-access-token") && !calls.contains(FETCH_TOKEN));
    assert_eq!(calls.matches("extraheader").count(), 0, "{calls}");
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    Ok(())
}

#[test]
fn fetch_base_judges_a_kept_header_by_its_server() -> TestResult {
    // A header kept for some other server (a runner's own configuration can
    // hold one) is not a credential for this fetch: the job token is passed.
    let root = scratch("fetch-base-other-server")?;
    let bin = tool_dir(&root)?;
    let work = one_commit_checkout(&root, "feature")?;
    git(
        &work,
        &[
            "config",
            "http.https://git.example.invalid/.extraheader",
            "AUTHORIZATION: basic elsewhere",
        ],
    )?;
    recording_git(&bin)?;
    let encoded = fetch_credential(&root, &bin)?;
    let run = fetch_base_step(&work, &bin, &[("GITHUB_BASE_REF", "main")])?;
    assert!(run.ok(), "{}", run.text());
    let calls = fs::read_to_string(work.join("git.env"))?;
    assert!(
        calls.contains(&format!(
            "fetch|http.https://github.com/.extraheader|AUTHORIZATION: basic {encoded}\n"
        )),
        "{calls}"
    );
    assert!(!calls.contains("fetch||"), "{calls}");

    // Alternate: a header kept for every server applies to this one too, so
    // the step adds none.
    let any_root = scratch("fetch-base-any-server")?;
    let any_bin = tool_dir(&any_root)?;
    let any = one_commit_checkout(&any_root, "feature")?;
    git(
        &any,
        &["config", "http.extraheader", "AUTHORIZATION: basic kept"],
    )?;
    recording_git(&any_bin)?;
    let run = fetch_base_step(&any, &any_bin, &[("GITHUB_BASE_REF", "main")])?;
    assert!(run.ok(), "{}", run.text());
    assert!(!run.text().contains("::add-mask::"), "{}", run.text());
    let calls = fs::read_to_string(any.join("git.env"))?;
    assert!(calls.contains("fetch||"), "{calls}");
    assert_eq!(calls.matches("extraheader").count(), 0, "{calls}");
    Ok(())
}

#[test]
fn fetch_base_keeps_git_settings_the_job_passed() -> TestResult {
    // A job can pass Git settings (a proxy, a certificate file) through the
    // same environment variables. The token goes after them, and the count
    // covers both.
    let root = scratch("fetch-base-job-settings")?;
    let bin = tool_dir(&root)?;
    recording_git(&bin)?;
    let work = one_commit_checkout(&root, "feature")?;
    let encoded = fetch_credential(&root, &bin)?;
    let run = fetch_base_step(
        &work,
        &bin,
        &[
            ("GITHUB_BASE_REF", "main"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "ripr.job-setting"),
            ("GIT_CONFIG_VALUE_0", "kept"),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert!(!run.text().contains("::warning"), "{}", run.text());
    let first = fs::read_to_string(work.join("git.env"))?;
    let next = fs::read_to_string(work.join("git.env.next"))?;
    let fetches: Vec<&str> = next
        .lines()
        .filter(|line| line.starts_with("fetch|"))
        .collect();
    assert!(!fetches.is_empty(), "{next}");
    for fetch in &fetches {
        assert_eq!(
            *fetch,
            format!("fetch|2|http.https://github.com/.extraheader|AUTHORIZATION: basic {encoded}"),
            "{next}"
        );
    }
    assert!(first.contains("fetch|ripr.job-setting|kept\n"), "{first}");
    assert!(!first.contains("fetch|http."), "{first}");
    // Git itself reads both entries during the step.
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    Ok(())
}

#[test]
fn fetch_base_fetches_the_default_branch_on_a_manual_run() -> TestResult {
    // A manual run on the default branch: the caller's ripr commands name
    // `origin/<default branch>`, which a one-commit checkout does not have.
    let event = [
        ("GITHUB_EVENT_NAME", "workflow_dispatch"),
        ("GITHUB_REF", "refs/heads/main"),
        ("RIPR_DEFAULT_BRANCH", "main"),
    ];
    let root = scratch("fetch-base-manual")?;
    let bin = tool_dir(&root)?;
    let work = one_commit_checkout(&root, "main")?;
    let run = fetch_base_step(&work, &bin, &event)?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );

    // Alternate: the Action's own check names the same base (#20395).
    let plain_root = scratch("fetch-base-manual-off")?;
    let plain_bin = tool_dir(&plain_root)?;
    let plain = one_commit_checkout(&plain_root, "main")?;
    let run = bash(
        &run_block(ACTION, "Pick the ripr check base")?,
        &plain,
        &plain_bin,
        &event,
    )?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&plain, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    Ok(())
}

/// The host `git`, for stand-ins that record or fail some calls and pass the
/// rest through.
fn real_git() -> TestResult<String> {
    let found = Command::new("sh").args(["-c", "command -v git"]).output()?;
    Ok(String::from_utf8_lossy(&found.stdout).trim().to_string())
}

fn git_succeeds(dir: &Path, args: &[&str]) -> TestResult<bool> {
    Ok(Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()?
        .status
        .success())
}

#[test]
fn a_default_shallow_checkout_is_deepened_until_it_meets_the_base() -> TestResult {
    let root = scratch("shallow")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    assert!(
        !git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?,
        "fixture must start at depth 1"
    );
    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "the checkout still has no merge base with origin/main: {}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn a_full_checkout_is_not_deepened() -> TestResult {
    // Discriminating alternate: a non-shallow single-branch checkout keeps
    // the plain base fetch and never runs `git fetch --deepen`.
    let root = scratch("not-shallow")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let real_git = real_git()?;
    stand_in(
        &bin,
        "git",
        &format!("echo \"$@\" >> \"$PWD/git.calls\"; exec {real_git} \"$@\""),
    )?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    let calls = fs::read_to_string(work.join("git.calls"))?;
    assert!(!calls.contains("--deepen"), "{calls}");
    assert!(!calls.contains("--depth"), "{calls}");
    Ok(())
}

/// Runs the check in a machine format with a stand-in `ripr` that prints
/// `report`, and returns the run and the job summary (#20396).
fn machine_summary(label: &str, format: &str, report: &str) -> TestResult<(Run, String)> {
    let root = scratch(label)?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", &format!("cat <<'REPORT'\n{report}\nREPORT"))?;
    let work = single_branch_clone(&root)?;
    let (run, summary, output) = check_with_format(&work, &bin, format)?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        summary.contains(&format!("The {format} report is the step output `report`.")),
        "{summary}"
    );
    assert!(output.contains("exit-code=0\n"), "{output}");
    outcome_step(&work, &bin, format, &output)
}

/// Runs the `Report the analysis outcome` step on the check step's `report`
/// output, appending to the same job summary file.
fn outcome_step(work: &Path, bin: &Path, format: &str, output: &str) -> TestResult<(Run, String)> {
    let report = output
        .lines()
        .find_map(|line| line.strip_prefix("report="))
        .ok_or("no report output")?;
    let summary = work.join("step-summary.md");
    let summary_env = summary.to_str().ok_or("path")?.to_string();
    let run = bash(
        &run_block(ACTION, "Report the analysis outcome")?,
        work,
        bin,
        &[
            ("RIPR_REPORT", report),
            ("RIPR_INPUT_FORMAT", format),
            ("GITHUB_STEP_SUMMARY", &summary_env),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    Ok((run, fs::read_to_string(&summary).unwrap_or_default()))
}

/// The leading `decoy` object holds a `kind` and a `finding_count` that a
/// reader not anchored on `analysis_outcome` would pick up.
const INCOMPLETE_JSON: &str = r#"{
  "schema_version": "0.2",
  "decoy": {
    "kind": "wrong_kind",
    "finding_count": 77
  },
  "analysis_outcome": {
    "analysis_complete": false,
    "outcome": {
      "kind": "analysis_incomplete",
      "counts": {
        "changed_file_count": 2,
        "finding_count": 0
      },
      "limitations": [{"kind": "unreadable_source", "path": "src/lib.rs"}]
    }
  },
  "findings": []
}"#;

#[test]
fn an_incomplete_json_report_is_not_summarized_as_a_clean_run() -> TestResult {
    let (run, summary) = machine_summary("incomplete-json", "json", INCOMPLETE_JSON)?;
    assert!(
        summary.contains(
            "**Analysis incomplete (`analysis_incomplete`): this is not a clean result.** \
             The report names what was not analyzed under `limitations`; \
             the analysis recorded 0 finding(s)."
        ),
        "{summary}"
    );
    assert!(!summary.contains("Analysis complete"), "{summary}");
    assert!(!summary.contains("wrong_kind"), "{summary}");
    assert!(
        run.text().contains(
            "::warning title=ripr check did not examine everything::The json report says the \
             analysis was incomplete (analysis_incomplete); this is not a clean result."
        ),
        "{}",
        run.text()
    );
    Ok(())
}

#[test]
fn an_incomplete_one_line_sarif_report_is_not_summarized_as_a_clean_run() -> TestResult {
    let report = r#"{"version":"2.1.0","runs":[{"tool":{"kind":"wrong_kind","finding_count":77},"properties":{"analysis_complete":false,"analysis_outcome":{"claim_boundary":"static","counts":{"finding_count":3},"kind":"analysis_incomplete","limitations":[]},"run_status":"incomplete"},"results":[{"kind":"review","properties":{"finding_count":9}}]}]}"#;
    let (run, summary) = machine_summary("incomplete-sarif", "sarif-compact", report)?;
    assert!(
        summary.contains(
            "**Analysis incomplete (`analysis_incomplete`): this is not a clean result.** \
             The report names what was not analyzed under `limitations`; \
             the analysis recorded 3 finding(s) (SARIF `results` can list fewer)."
        ),
        "{summary}"
    );
    assert!(
        run.text().contains(
            "::warning title=ripr check did not examine everything::The sarif-compact report"
        ),
        "{}",
        run.text()
    );
    Ok(())
}

fn complete_json(kind: &str, findings: u32) -> String {
    INCOMPLETE_JSON
        .replace(
            "\"analysis_complete\": false",
            "\"analysis_complete\": true",
        )
        .replace("analysis_incomplete", kind)
        .replace(
            "\"finding_count\": 0",
            &format!("\"finding_count\": {findings}"),
        )
}

#[test]
fn a_complete_json_report_states_its_outcome_and_finding_count() -> TestResult {
    let report = complete_json("complete_with_findings", 4);
    let (run, summary) = machine_summary("complete-json", "json", &report)?;
    assert!(
        summary.contains(
            "Analysis complete (`complete_with_findings`): the analysis recorded 4 finding(s)."
        ),
        "{summary}"
    );
    assert!(!summary.contains("incomplete"), "{summary}");
    assert!(!summary.contains("only part"), "{summary}");
    assert!(!run.text().contains("::warning"), "{}", run.text());
    Ok(())
}

/// A bounded document holds fewer findings than the analysis recorded, so
/// the count must not read as the report's content.
#[test]
fn a_bounded_json_report_says_it_holds_only_part_of_the_findings() -> TestResult {
    let report = complete_json("complete_with_findings", 4).replace(
        "\"limitations\":",
        "\"document_complete\": false,\n      \"limitations\":",
    );
    assert!(report.contains("\"document_complete\": false"), "{report}");
    let (_, summary) = machine_summary("bounded-json", "json", &report)?;
    assert!(
        summary.contains(
            "the analysis recorded 4 finding(s), and the report holds only part of them \
             (`\"document_complete\": false`)."
        ),
        "{summary}"
    );
    Ok(())
}

/// An empty diff or a docs-only diff is a complete analysis of nothing; it
/// must not read as "0 findings, all clear".
#[test]
fn a_run_with_nothing_to_examine_is_not_summarized_as_a_clean_run() -> TestResult {
    let (run, summary) = machine_summary("no-scope", "json", &complete_json("no_scope", 0))?;
    assert!(
        summary.contains(
            "**No changed behavior was checked (`no_scope`): zero findings here is not a clean result.**"
        ),
        "{summary}"
    );
    assert!(!summary.contains("Analysis complete"), "{summary}");
    assert!(
        run.text().contains(
            "::warning title=ripr check did not examine everything::The json report says ripr \
             had nothing to check (no_scope); zero findings is not a clean result."
        ),
        "{}",
        run.text()
    );

    let report = complete_json("no_behavioral_candidates", 0);
    let (run, summary) = machine_summary("docs-only", "json", &report)?;
    assert!(
        summary.contains("**No changed behavior was checked (`no_behavioral_candidates`):"),
        "{summary}"
    );
    assert!(!run.text().contains("::warning"), "{}", run.text());
    Ok(())
}

/// A report from a ripr that predates the outcome fields gets no outcome
/// line, and neither does a human report that happens to quote the field.
#[test]
fn a_report_without_the_outcome_fields_adds_no_outcome_line() -> TestResult {
    let (run, summary) = machine_summary("older-json", "json", r#"{"findings": []}"#)?;
    assert!(!summary.contains("Analysis"), "{summary}");
    assert!(!run.text().contains("::warning"), "{}", run.text());

    let root = scratch("human-quoting-field")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", r#"echo '"analysis_complete": false'"#)?;
    let work = single_branch_clone(&root)?;
    let (run, _, output) = check_with_files(&work, &bin)?;
    assert!(run.ok(), "{}", run.text());
    let (run, summary) = outcome_step(&work, &bin, "human", &output)?;
    assert!(!summary.contains("Analysis incomplete"), "{summary}");
    assert!(!run.text().contains("::warning"), "{}", run.text());
    Ok(())
}

fn check_with_files(work: &Path, bin: &Path) -> TestResult<(Run, String, String)> {
    check_with_format(work, bin, "human")
}

fn check_with_format(work: &Path, bin: &Path, format: &str) -> TestResult<(Run, String, String)> {
    let summary = work.join("step-summary.md");
    let output = work.join("step-output.txt");
    let summary_env = summary.to_str().ok_or("path")?.to_string();
    let output_env = output.to_str().ok_or("path")?.to_string();
    let run = check_steps(
        work,
        bin,
        &[
            ("RIPR_INPUT_BASE", "origin/feature~1"),
            ("RIPR_INPUT_MODE", "draft"),
            ("RIPR_INPUT_FORMAT", format),
            ("GITHUB_STEP_SUMMARY", &summary_env),
            ("GITHUB_OUTPUT", &output_env),
        ],
    )?;
    let summary = fs::read_to_string(&summary).unwrap_or_default();
    let output = fs::read_to_string(&output).unwrap_or_default();
    Ok((run, summary, output))
}

#[test]
fn a_completed_check_lands_in_the_job_summary_and_outputs() -> TestResult {
    let root = scratch("summary")?;
    let bin = tool_dir(&root)?;
    stand_in(
        &bin,
        "ripr",
        "echo 'Start here: src/lib.rs:3 weakly_exposed'",
    )?;
    let work = single_branch_clone(&root)?;
    let (run, summary, output) = check_with_files(&work, &bin)?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        run.text().contains("Start here: src/lib.rs:3"),
        "{}",
        run.text()
    );
    assert!(summary.contains("### ripr check"), "{summary}");
    assert!(summary.contains("never fail this step"), "{summary}");
    assert!(
        summary.contains("Start here: src/lib.rs:3 weakly_exposed"),
        "{summary}"
    );
    assert!(output.contains("exit-code=0\n"), "{output}");
    let report = output
        .lines()
        .find_map(|line| line.strip_prefix("report="))
        .ok_or("no report output")?;
    assert!(
        fs::read_to_string(report)?.contains("weakly_exposed"),
        "report file {report}"
    );
    assert!(!run.text().contains("::error"), "{}", run.text());
    Ok(())
}

/// A report or a refusal quotes source text. A line of backticks in it does
/// not close the summary's text block, so what follows never renders.
#[test]
fn quoted_text_cannot_close_the_summary_block() -> TestResult {
    let root = scratch("summary-fence")?;
    let bin = tool_dir(&root)?;
    let work = single_branch_clone(&root)?;
    for (stream, exit) in [("1", "0"), ("2", "2")] {
        stand_in(
            &bin,
            "ripr",
            &format!(
                "printf 'one\\n````\\n  `````` \\n![x](https://example.com)\\n' >&{stream}\nexit {exit}"
            ),
        )?;
        let (_run, summary, _output) = check_with_files(&work, &bin)?;
        let block = summary
            .rsplit("````text\n")
            .next()
            .and_then(|rest| rest.split_once("\n````\n"))
            .map(|(block, _)| block)
            .ok_or_else(|| format!("no text block:\n{summary}"))?;
        assert_eq!(
            block, "one\n    ````\n      `````` \n![x](https://example.com)",
            "{summary}"
        );
        fs::remove_file(work.join("step-summary.md"))?;
    }
    Ok(())
}

/// Runs the check with `RIPR_CACHE_DIR` set, as the Action's step env does,
/// and returns the step's `cache-written` output. `restored` seeds the cache
/// directory first, dated an hour back, as a fallback-key restore leaves it.
fn cache_written_after(label: &str, restored: bool, ripr: &str) -> TestResult<String> {
    let root = scratch(label)?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", ripr)?;
    let work = single_branch_clone(&root)?;
    let output = work.join("step-output.txt");
    let output_env = output.to_str().ok_or("path")?.to_string();
    let cache = root.join("ripr-cache");
    let cache_env = cache.to_str().ok_or("path")?.to_string();
    if restored {
        let entry = cache.join("repo-file-facts").join("old.json");
        fs::create_dir_all(entry.parent().ok_or("parent")?)?;
        fs::write(&entry, "restored")?;
        let hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(&entry)?
            .set_modified(hour_ago)?;
    }
    let run = check_steps(
        &work,
        &bin,
        &[
            ("RIPR_INPUT_BASE", "origin/feature~1"),
            ("RIPR_INPUT_MODE", "draft"),
            ("RIPR_INPUT_FORMAT", "human"),
            ("RIPR_CACHE_DIR", &cache_env),
            ("GITHUB_OUTPUT", &output_env),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    let output = fs::read_to_string(&output)?;
    Ok(output
        .lines()
        .find_map(|line| line.strip_prefix("cache-written="))
        .ok_or_else(|| format!("no cache-written output in {output}"))?
        .to_string())
}

/// #18041: ripr 0.10.0 (the Action's pinned default until 0.11.0 ships)
/// never writes `RIPR_CACHE_DIR`, so a save step that always ran warned
/// "Path Validation Error" on every run. The check reports whether this run
/// wrote a cache file, and the save step runs only then: entries restored
/// from a fallback key that the check left untouched are not saved again
/// under the new key.
#[test]
fn the_cache_is_saved_only_when_ripr_wrote_one() -> TestResult {
    let write = "mkdir -p \"$RIPR_CACHE_DIR/repo-file-facts\" && echo entry > \"$RIPR_CACHE_DIR/repo-file-facts/a.json\"";
    let rewrite = "echo changed > \"$RIPR_CACHE_DIR/repo-file-facts/old.json\"";
    for (label, restored, ripr, expected) in [
        ("cache-none", false, "echo 'no cache support'", "false"),
        ("cache-written", false, write, "true"),
        // An empty directory is not a cache worth saving.
        (
            "cache-empty",
            false,
            "mkdir -p \"$RIPR_CACHE_DIR\"",
            "false",
        ),
        // A fallback restore followed by a check that wrote nothing.
        ("cache-restored-noop", true, "echo 'all hits'", "false"),
        ("cache-restored-new", true, write, "true"),
        ("cache-restored-rewrite", true, rewrite, "true"),
        // A warm run refreshes only its retention marker.
        (
            "cache-restored-use-marker",
            true,
            "mkdir -p \"$RIPR_CACHE_DIR/repo-file-facts/.build-use\" && : > \"$RIPR_CACHE_DIR/repo-file-facts/.build-use/564916a7acf5e690\"",
            "false",
        ),
    ] {
        assert_eq!(
            cache_written_after(label, restored, ripr)?,
            expected,
            "{label}"
        );
    }

    let save = ACTION
        .split("- name: Save ripr analysis cache")
        .nth(1)
        .ok_or("no save step")?;
    let save = save.split("\n    - name: ").next().unwrap_or(save);
    assert!(
        save.contains("steps.check.outputs.cache-written == 'true'"),
        "{save}"
    );
    assert!(
        save.contains("steps.restore.outputs.cache-hit != 'true'"),
        "{save}"
    );
    assert!(save.contains("uses: actions/cache/save@"), "{save}");
    // macOS find has no GNU `-quit`; an unsupported primary would silently
    // read as "nothing written" there and never save.
    let check = run_block(ACTION, "Run ripr check")?;
    assert!(!check.contains("-quit"), "{check}");
    assert!(
        ACTION.contains("uses: actions/cache/restore@"),
        "restore must not save in a post step"
    );
    assert!(
        !ACTION.contains("uses: actions/cache@"),
        "the combined cache action saves in a post step that cannot be skipped"
    );
    Ok(())
}

#[test]
fn a_check_that_could_not_complete_fails_with_its_reason() -> TestResult {
    let root = scratch("failed")?;
    let bin = tool_dir(&root)?;
    stand_in(
        &bin,
        "ripr",
        "echo 'This is a shallow clone, so `origin/main` and `HEAD` share no fetched history.' >&2\necho '100% sure' >&2\nexit 2",
    )?;
    let work = single_branch_clone(&root)?;
    let (run, summary, output) = check_with_files(&work, &bin)?;
    assert_eq!(run.output.status.code(), Some(2), "{}", run.text());
    assert!(
        run.text().contains(
            "::error title=ripr check exited 2::ripr could not complete the analysis (usage, configuration or operational error). This is a shallow clone"
        ),
        "{}",
        run.text()
    );
    // One annotation line: newlines and `%` are escaped, not emitted raw.
    assert!(
        run.text().contains("history.%0A100%25 sure"),
        "{}",
        run.text()
    );
    assert!(
        summary.contains("**Exit 2: ripr could not complete"),
        "{summary}"
    );
    assert!(summary.contains("share no fetched history"), "{summary}");
    assert!(output.contains("exit-code=2\n"), "{output}");
    Ok(())
}

#[test]
fn a_shallow_checkout_that_already_has_the_base_is_still_deepened() -> TestResult {
    let root = scratch("shallow-base")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    git(
        &work,
        &[
            "fetch",
            "-q",
            "--depth=1",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    )?;
    assert!(
        !git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "fixture must start with the base but no merge base"
    );
    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    Ok(())
}

/// #20408: a branch that shares no history with the base. Deepening soon
/// makes the checkout complete; the loop must stop there instead of asking
/// git to unshallow a complete repository and warning about the failure.
#[test]
fn a_branch_with_unrelated_history_does_not_warn_about_the_full_history() -> TestResult {
    let root = scratch("unrelated-history")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "main"])?;
    fs::write(origin.join("a.txt"), "main")?;
    git(&origin, &["add", "."])?;
    git(&origin, &["commit", "-qm", "main"])?;
    git(&origin, &["checkout", "-q", "--orphan", "feature"])?;
    for n in 0..2 {
        fs::write(origin.join("a.txt"), format!("feature {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "feature"])?;
    }
    let work = root.join("work");
    let url = format!("file://{}", origin.display());
    git(
        &root,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            "feature",
            &url,
            work.to_str().ok_or("path")?,
        ],
    )?;
    assert!(
        !git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?,
        "fixture must start at depth 1"
    );
    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        !git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "fixture must keep the histories unrelated"
    );
    assert!(
        git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?,
        "the checkout was not deepened: {}",
        run.text()
    );
    for unwanted in [
        "could not fetch the full history",
        "--unshallow",
        "::warning::",
    ] {
        assert!(!run.text().contains(unwanted), "{}", run.text());
    }
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn a_failed_deepen_warns_once_and_leaves_the_message_to_ripr() -> TestResult {
    let root = scratch("deepen-fails")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    let real_git = real_git()?;
    stand_in(
        &bin,
        "git",
        &format!(
            "for a in \"$@\"; do case \"$a\" in --deepen=*) echo deepen >> \"$PWD/deepen.calls\"; exit 1 ;; esac; done; exec {real_git} \"$@\""
        ),
    )?;
    let run = check(&work, &bin, "", Some("main"))?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        run.text().contains("could not deepen the shallow checkout"),
        "{}",
        run.text()
    );
    assert_eq!(fs::read_to_string(work.join("deepen.calls"))?, "deepen\n");
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn replayed_report_text_cannot_issue_workflow_commands() -> TestResult {
    let root = scratch("stop-commands")?;
    let bin = tool_dir(&root)?;
    stand_in(
        &bin,
        "ripr",
        "echo '::add-mask::quoted source'\nprintf '::add-mask::quoted stderr' >&2",
    )?;
    let work = single_branch_clone(&root)?;
    let (run, _, _) = check_with_files(&work, &bin)?;
    assert!(run.ok(), "{}", run.text());
    let out = String::from_utf8_lossy(&run.output.stdout).to_string();
    let stop = out
        .find("::stop-commands::ripr-")
        .ok_or_else(|| out.clone())?;
    let token = out[stop + "::stop-commands::".len()..]
        .lines()
        .next()
        .ok_or("token")?
        .to_string();
    let quoted = out
        .find("::add-mask::quoted source")
        .ok_or_else(|| out.clone())?;
    let quoted_stderr = out
        .find("::add-mask::quoted stderr")
        .ok_or_else(|| out.clone())?;
    let resume = out
        .find(&format!("::{token}::"))
        .ok_or_else(|| out.clone())?;
    assert!(stop < quoted && quoted < resume, "{out}");
    assert!(stop < quoted_stderr && quoted_stderr < resume, "{out}");
    // stderr ended without a newline; the resume marker still starts a line.
    assert!(out.contains(&format!("\n::{token}::\n")), "{out}");

    // Discriminating alternate: the github format is meant to annotate.
    stand_in(
        &bin,
        "ripr",
        "printf '::warning file=src/lib.rs,line=3::gap'\necho '::add-mask::quoted stderr' >&2",
    )?;
    let run = bash(
        &run_block(ACTION, "Run ripr check")?,
        &work,
        &bin,
        &[
            ("RIPR_BASE", "origin/feature~1"),
            ("RIPR_INPUT_MODE", "draft"),
            ("RIPR_INPUT_FORMAT", "github"),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    // The annotations come before the guard; ripr's stderr stays inside it.
    let out = String::from_utf8_lossy(&run.output.stdout).to_string();
    let annotation = out
        .find("::warning file=src/lib.rs")
        .ok_or_else(|| out.clone())?;
    let stop = out
        .find("::stop-commands::ripr-")
        .ok_or_else(|| out.clone())?;
    let quoted_stderr = out
        .find("::add-mask::quoted stderr")
        .ok_or_else(|| out.clone())?;
    assert!(annotation < stop && stop < quoted_stderr, "{out}");
    // The report ended without a newline; the stop marker still starts a line.
    assert!(out.contains("\n::stop-commands::ripr-"), "{out}");
    Ok(())
}

#[test]
fn each_invocation_keeps_its_own_report() -> TestResult {
    // Two checks in one job share RUNNER_TEMP; the first `report` output must
    // still hold the first report after the second check runs.
    let root = scratch("two-reports")?;
    let bin = tool_dir(&root)?;
    let work = single_branch_clone(&root)?;
    let report_of = |text: &str| -> TestResult<String> {
        stand_in(&bin, "ripr", &format!("echo '{text}'"))?;
        let (run, _, output) = check_with_files(&work, &bin)?;
        assert!(run.ok(), "{}", run.text());
        fs::remove_file(work.join("step-output.txt"))?;
        Ok(output
            .lines()
            .find_map(|line| line.strip_prefix("report="))
            .ok_or("no report output")?
            .to_string())
    };
    let first = report_of("first check")?;
    let second = report_of("second check")?;
    assert_ne!(first, second);
    assert_eq!(fs::read_to_string(&first)?, "first check\n");
    assert_eq!(fs::read_to_string(&second)?, "second check\n");
    Ok(())
}

/// Runs the check step with extra event variables, as a push or a pull
/// request job sets them.
fn check_event(work: &Path, bin: &Path, base: &str, event: &[(&str, &str)]) -> TestResult<Run> {
    let mut env = vec![
        ("RIPR_INPUT_BASE", base),
        ("RIPR_INPUT_MODE", "draft"),
        ("RIPR_INPUT_FORMAT", "human"),
    ];
    env.extend_from_slice(event);
    check_steps(work, bin, &env)
}

fn origin_rev(root: &Path, rev: &str) -> TestResult<String> {
    let out = Command::new("git")
        .args(["rev-parse", rev])
        .current_dir(root.join("origin"))
        .output()?;
    assert!(out.status.success(), "rev-parse {rev}");
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[test]
fn an_explicit_branch_base_on_a_shallow_checkout_is_fetched_and_deepened() -> TestResult {
    // #15399: an explicit `base: origin/main` got no fetch and no deepen, so
    // the default shallow checkout reported a missing merge base.
    let root = scratch("explicit-shallow")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    let run = check(&work, &bin, "origin/main", None)?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn a_bare_branch_base_the_checkout_lacks_is_fetched_as_its_remote_branch() -> TestResult {
    let root = scratch("explicit-bare")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "main", None)?;
    assert!(run.ok(), "{}", run.text());
    assert!(git_succeeds(
        &work,
        &["rev-parse", "--verify", "--quiet", "origin/main^{commit}"]
    )?);
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn a_bare_base_that_is_no_remote_branch_reaches_ripr_unchanged() -> TestResult {
    // A tag or other ref the checkout lacks is not renamed to `origin/<name>`,
    // so ripr's missing-base message names what the workflow asked for.
    let root = scratch("explicit-bare-missing")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = single_branch_clone(&root)?;
    let run = check(&work, &bin, "v9.9.9", None)?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        run.text().contains("could not fetch the base 'v9.9.9'"),
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base v9.9.9"
    );
    Ok(())
}

#[test]
fn a_base_that_looks_like_an_option_is_refused_before_git_or_ripr_run() -> TestResult {
    let root = scratch("dash-base")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    stand_in(&bin, "git", "echo \"$@\" >> \"$PWD/git.calls\"")?;
    let work = root.join("work");
    fs::create_dir_all(&work)?;
    let run = check(&work, &bin, "--upload-pack=touch pwned", None)?;
    assert_eq!(run.output.status.code(), Some(2), "{}", run.text());
    assert!(
        run.text().contains("::error title=ripr check input::"),
        "{}",
        run.text()
    );
    assert!(!work.join("ripr.argv").exists(), "ripr ran");
    assert!(!work.join("git.calls").exists(), "git ran");
    Ok(())
}

#[test]
fn a_push_to_another_branch_compares_with_the_fetched_default_branch() -> TestResult {
    let root = scratch("push-branch")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    let before = origin_rev(&root, "feature~1")?;
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "push"),
            ("GITHUB_REF", "refs/heads/feature"),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", &before),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

/// A `--depth 1` clone of `main` after a push of two commits.
fn shallow_default_clone(root: &Path) -> TestResult<PathBuf> {
    shallow_clone_of_default(root, "main")
}

/// The same, for a repository whose default branch is `branch`.
fn shallow_clone_of_default(root: &Path, branch: &str) -> TestResult<PathBuf> {
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", branch])?;
    for n in 0..4 {
        fs::write(origin.join("a.txt"), format!("main {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "main"])?;
    }
    let work = root.join("work");
    let url = format!("file://{}", origin.display());
    git(
        root,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            branch,
            &url,
            work.to_str().ok_or("path")?,
        ],
    )?;
    Ok(work)
}

#[test]
fn a_push_to_the_default_branch_compares_with_the_commit_before_the_push() -> TestResult {
    // #15399: comparing the default branch with itself found nothing to check.
    let root = scratch("push-default")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_default_clone(&root)?;
    let before = origin_rev(&root, "main~2")?;
    assert!(
        !git_succeeds(&work, &["cat-file", "-e", &format!("{before}^{{commit}}")])?,
        "fixture must start without the commit before the push"
    );
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "push"),
            ("GITHUB_REF", "refs/heads/main"),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", &before),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", &before])?,
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        format!("check --root . --mode draft --format human --base {before}")
    );
    Ok(())
}

/// A force push can leave `before` naming a commit the remote no longer
/// has. No fetch brings it back, so the step compares with the default
/// branch itself and says so, instead of failing with fetch advice (#20404).
#[test]
fn a_push_whose_before_commit_is_gone_compares_with_the_default_branch() -> TestResult {
    let root = scratch("push-before-gone")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_default_clone(&root)?;
    let before = "1111111111111111111111111111111111111111";
    assert!(
        !git_succeeds(&work, &["cat-file", "-e", &format!("{before}^{{commit}}")])?,
        "fixture must not hold the commit before the push"
    );
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "push"),
            ("GITHUB_REF", "refs/heads/main"),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", before),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert!(
        run.text().contains(
            "::warning::could not fetch the commit before this push; the remote no longer has \
             it (a force push removes it), so this run compares with origin/main and has \
             nothing to check"
        ),
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

/// Control for #20404: a fetch that fails for any other reason (here an
/// unreachable remote) must not turn into an empty comparison. The step
/// keeps the commit as the base, so ripr reports the missing base.
#[test]
fn a_push_whose_before_commit_cannot_be_reached_keeps_it_as_the_base() -> TestResult {
    let root = scratch("push-before-unreachable")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_default_clone(&root)?;
    let before = origin_rev(&root, "main~2")?;
    assert!(
        !git_succeeds(&work, &["cat-file", "-e", &format!("{before}^{{commit}}")])?,
        "fixture must start without the commit before the push"
    );
    let nowhere = root.join("no-such-remote");
    git(
        &work,
        &[
            "remote",
            "set-url",
            "origin",
            nowhere.to_str().ok_or("path")?,
        ],
    )?;
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "push"),
            ("GITHUB_REF", "refs/heads/main"),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", &before),
        ],
    )?;
    assert!(
        run.text().contains(
            "::warning::could not fetch the commit before this push; ripr will report the \
             missing base"
        ),
        "{}",
        run.text()
    );
    assert!(!run.text().contains("nothing to check"), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        format!("check --root . --mode draft --format human --base {before}")
    );
    Ok(())
}

#[test]
fn a_run_with_no_push_on_another_ref_compares_with_the_fetched_default_branch() -> TestResult {
    // #17884: a manual run on a feature branch and a merge queue group have
    // no pull request base and no push; with the default shallow checkout
    // ripr found no base branch and the step failed with exit 2. The merge
    // queue case here is an event that carries no base commit.
    for (label, event, git_ref) in [
        ("manual-branch", "workflow_dispatch", "refs/heads/feature"),
        (
            "merge-group",
            "merge_group",
            "refs/heads/gh-readonly-queue/main/pr-7-0123abc",
        ),
        ("review", "pull_request_review", "refs/pull/7/merge"),
    ] {
        let root = scratch(label)?;
        let bin = tool_dir(&root)?;
        stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
        let work = shallow_clone(&root)?;
        assert!(
            !git_succeeds(&work, &["rev-parse", "--verify", "origin/main^{commit}"])?,
            "{label}: fixture must start without origin/main"
        );
        let run = check_event(
            &work,
            &bin,
            "",
            &[
                ("GITHUB_EVENT_NAME", event),
                ("GITHUB_REF", git_ref),
                ("RIPR_DEFAULT_BRANCH", "main"),
                ("RIPR_EVENT_BEFORE", ""),
            ],
        )?;
        assert!(run.ok(), "{label}: {}", run.text());
        assert!(
            git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
            "{label}: {}",
            run.text()
        );
        assert_eq!(
            recorded_argv(&work)?,
            "check --root . --mode draft --format human --base origin/main",
            "{label}"
        );
    }
    Ok(())
}

/// A `--depth 1` clone of a merge queue branch that targets `release/1.x`,
/// a branch with three backport commits `main` does not have. Returns the
/// checkout and the release tip the queued commit was built on.
fn shallow_release_queue_clone(root: &Path, queue: &str) -> TestResult<(PathBuf, String)> {
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "main"])?;
    fs::write(origin.join("a.txt"), "main")?;
    git(&origin, &["add", "."])?;
    git(&origin, &["commit", "-qm", "main"])?;
    git(&origin, &["checkout", "-qb", "release/1.x"])?;
    for n in 0..3 {
        fs::write(origin.join("r.txt"), format!("backport {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "backport"])?;
    }
    git(&origin, &["checkout", "-qb", queue])?;
    fs::write(origin.join("q.txt"), "queued")?;
    git(&origin, &["add", "."])?;
    git(&origin, &["commit", "-qm", "queued"])?;
    git(&origin, &["checkout", "-q", "main"])?;
    fs::write(origin.join("a.txt"), "main moved")?;
    git(&origin, &["commit", "-qam", "main moved"])?;
    let work = root.join("work");
    let url = format!("file://{}", origin.display());
    git(
        root,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            queue,
            &url,
            work.to_str().ok_or("path")?,
        ],
    )?;
    let built_on = origin_rev(root, "release/1.x")?;
    Ok((work, built_on))
}

#[test]
fn a_merge_queue_group_compares_with_the_commit_it_was_built_on() -> TestResult {
    // A queue that targets a release branch: comparing with the default
    // branch would report the release branch's backports on every queued
    // pull request, although the target already had them.
    let queue = "gh-readonly-queue/release/1.x/pr-7-0123abc";
    let root = scratch("merge-group-release")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let (work, built_on) = shallow_release_queue_clone(&root, queue)?;
    assert!(
        !git_succeeds(
            &work,
            &["cat-file", "-e", &format!("{built_on}^{{commit}}")]
        )?,
        "fixture must start without the commit the group was built on"
    );
    let git_ref = format!("refs/heads/{queue}");
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "merge_group"),
            ("GITHUB_REF", &git_ref),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", ""),
            ("RIPR_MERGE_GROUP_BASE", &built_on),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        format!("check --root . --mode draft --format human --base {built_on}")
    );
    // The compared range is the queued commit alone: its parent is the base.
    for (older, newer) in [(built_on.as_str(), "HEAD~1"), ("HEAD~1", built_on.as_str())] {
        assert!(
            git_succeeds(&work, &["merge-base", "--is-ancestor", older, newer])?,
            "{older} is not an ancestor of {newer}: {}",
            run.text()
        );
    }
    assert!(
        !git_succeeds(&work, &["rev-parse", "--verify", "origin/main^{commit}"])?,
        "the default branch is not the base, so it is not fetched"
    );
    Ok(())
}

#[test]
fn a_merge_group_base_is_ignored_outside_a_merge_queue_run() -> TestResult {
    // The value is read only for a merge queue event; a stray one on a
    // manual run must not replace the default branch as the base.
    let queue = "gh-readonly-queue/release/1.x/pr-7-0123abc";
    let root = scratch("merge-group-stray")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let (work, built_on) = shallow_release_queue_clone(&root, queue)?;
    let git_ref = format!("refs/heads/{queue}");
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "workflow_dispatch"),
            ("GITHUB_REF", &git_ref),
            ("RIPR_DEFAULT_BRANCH", "main"),
            ("RIPR_EVENT_BEFORE", ""),
            ("RIPR_MERGE_GROUP_BASE", &built_on),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn a_run_with_no_push_on_the_default_branch_compares_with_it_by_name() -> TestResult {
    // #20395: with no earlier commit the base was left to ripr, which knows
    // only `main` and `master`, so a `trunk` repository failed with exit 2.
    // A stray `before` value must not become the base.
    let zero = "0".repeat(40);
    for branch in ["main", "trunk", "develop"] {
        for event in ["workflow_dispatch", "schedule", "push"] {
            let label = format!("{branch}-{event}");
            let root = scratch(&label)?;
            let bin = tool_dir(&root)?;
            stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
            let work = shallow_clone_of_default(&root, branch)?;
            let stray = origin_rev(&root, &format!("{branch}~2"))?;
            let before = if event == "push" { &zero } else { &stray };
            let git_ref = format!("refs/heads/{branch}");
            let run = check_event(
                &work,
                &bin,
                "",
                &[
                    ("GITHUB_EVENT_NAME", event),
                    ("GITHUB_REF", &git_ref),
                    ("RIPR_DEFAULT_BRANCH", branch),
                    ("RIPR_EVENT_BEFORE", before),
                ],
            )?;
            assert!(run.ok(), "{label}: {}", run.text());
            assert_eq!(
                recorded_argv(&work)?,
                format!("check --root . --mode draft --format human --base origin/{branch}"),
                "{label}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_stale_main_beside_the_default_branch_is_not_the_base() -> TestResult {
    // #20395: with full history, ripr's own detection picked a `main` left
    // behind `trunk` and reported the commits between them.
    let root = scratch("stale-main")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let origin = root.join("origin");
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "trunk"])?;
    for n in 0..3 {
        fs::write(origin.join("a.txt"), format!("trunk {n}"))?;
        git(&origin, &["add", "."])?;
        git(&origin, &["commit", "-qm", "trunk"])?;
    }
    git(&origin, &["branch", "main", "HEAD~2"])?;
    let work = root.join("work");
    git(
        &root,
        &[
            "clone",
            "-q",
            origin.to_str().ok_or("path")?,
            work.to_str().ok_or("path")?,
        ],
    )?;
    assert!(
        git_succeeds(&work, &["rev-parse", "--verify", "--quiet", "origin/main"])?,
        "fixture must hold the stale branch"
    );
    let run = check_event(
        &work,
        &bin,
        "",
        &[
            ("GITHUB_EVENT_NAME", "schedule"),
            ("GITHUB_REF", "refs/heads/trunk"),
            ("RIPR_DEFAULT_BRANCH", "trunk"),
        ],
    )?;
    assert!(run.ok(), "{}", run.text());
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/trunk"
    );
    Ok(())
}

#[test]
fn a_configured_base_ref_is_left_to_ripr_on_the_default_branch() -> TestResult {
    // `analysis.base_ref` is the repository's own choice (#17771); passing
    // `--base` would replace it. A commented-out key chooses nothing.
    for (label, config, expected) in [
        (
            "table",
            "[analysis]\nbase_ref = \"v1\"\n",
            "check --root . --mode draft --format human",
        ),
        (
            "dotted",
            "analysis.base_ref = \"v1\"\n",
            "check --root . --mode draft --format human",
        ),
        (
            "commented",
            "[analysis]\n# base_ref = \"v1\"\n",
            "check --root . --mode draft --format human --base origin/trunk",
        ),
    ] {
        let root = scratch(&format!("base-ref-{label}"))?;
        let bin = tool_dir(&root)?;
        stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
        let work = shallow_clone_of_default(&root, "trunk")?;
        fs::write(work.join("ripr.toml"), config)?;
        let run = check_event(
            &work,
            &bin,
            "",
            &[
                ("GITHUB_EVENT_NAME", "schedule"),
                ("GITHUB_REF", "refs/heads/trunk"),
                ("RIPR_DEFAULT_BRANCH", "trunk"),
            ],
        )?;
        assert!(run.ok(), "{label}: {}", run.text());
        assert_eq!(recorded_argv(&work)?, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_full_branch_ref_base_is_fetched_as_its_remote_branch() -> TestResult {
    // #20408: `refs/heads/main` was fetched as `refs/heads/refs/heads/main`.
    let root = scratch("full-ref-base")?;
    let bin = tool_dir(&root)?;
    stand_in(&bin, "ripr", "echo \"$@\" > \"$PWD/ripr.argv\"")?;
    let work = shallow_clone(&root)?;
    let run = check_event(&work, &bin, "refs/heads/main", &[])?;
    assert!(run.ok(), "{}", run.text());
    assert!(!run.text().contains("::warning::"), "{}", run.text());
    assert!(
        git_succeeds(&work, &["merge-base", "HEAD", "origin/main"])?,
        "{}",
        run.text()
    );
    assert_eq!(
        recorded_argv(&work)?,
        "check --root . --mode draft --format human --base origin/main"
    );
    Ok(())
}

#[test]
fn the_failure_reason_keeps_the_fix_hint_and_drops_progress_lines() -> TestResult {
    let root = scratch("reason")?;
    let bin = tool_dir(&root)?;
    stand_in(
        &bin,
        "ripr",
        "for n in 1 2 3; do echo \"ripr progress: analyzing $n\" >&2; done\n\
         echo 'ripr could not read ripr.toml:' >&2\n\
         echo '  unknown key `mdoe` at line 3' >&2\n\
         echo '  did you mean `mode`?' >&2\n\
         echo 'Fix: rename the key, then run ripr doctor' >&2\n\
         exit 2",
    )?;
    let work = single_branch_clone(&root)?;
    let (run, summary, _) = check_with_files(&work, &bin)?;
    assert_eq!(run.output.status.code(), Some(2), "{}", run.text());
    let error = run
        .text()
        .lines()
        .find(|line| line.starts_with("::error title=ripr check exited 2::"))
        .ok_or("no error annotation")?
        .to_string();
    assert!(error.contains("Fix: rename the key"), "{error}");
    assert!(!error.contains("ripr progress:"), "{error}");
    assert!(summary.contains("did you mean `mode`?"), "{summary}");
    Ok(())
}

#[test]
fn the_action_silences_progress_without_a_flag_a_pinned_release_may_lack() -> TestResult {
    // `--quiet` on `ripr check` is newer than the default pinned release, so
    // the argv stays flag-free (the recorded-argv tests above) and the
    // environment switch, ignored by releases that predate it, does the work.
    assert!(ACTION.contains("RIPR_QUIET: '1'"));
    assert!(ACTION.contains("'Analysis mode: instant, draft, fast, deep, or ready'"));
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod first_run_archive {
    use super::*;

    const WORKFLOW: &str = include_str!("../../../.github/workflows/first-run-archive.yml");
    const QUICKSTART: &str = include_str!("../../../docs/QUICKSTART.md");
    const README: &str = include_str!("../../../README.md");

    fn archive_fixture(case: &str) -> TestResult<(PathBuf, PathBuf)> {
        let root = scratch(case)?;
        let bin = tool_dir(&root)?;
        let served = root.join("served");
        fs::create_dir(&served)?;
        // Both commands report the same version. Separate markers identify which ran.
        stand_in(
            &served,
            "ripr",
            "touch \"$HOME/archive.called\"; echo 'ripr 0.10.0'",
        )?;
        stand_in(
            &bin,
            "ripr",
            "touch \"$HOME/ambient.called\"; echo 'ripr 0.10.0'",
        )?;
        stand_in_download(
            &bin,
            "case \"$2\" in
               *.sha256) [ \"$CASE\" != checksum-download-failed ] || exit 22
                         cp \"$HOME/served/checksum\" \"$(basename \"$2\")\" ;;
               *) cp \"$HOME/served/archive\" \"$(basename \"$2\")\" ;;
             esac",
        )?;
        fs::write(served.join("README-server.txt"), "archive fixture\n")?;
        let member = if case == "executable-missing" {
            "README-server.txt"
        } else {
            "ripr"
        };
        let prepare = bash(
            "tar -czf served/archive -C served \"$ARCHIVE_MEMBER\"
             { sha256sum served/archive || shasum -a 256 served/archive; } | awk '{print $1}' > served/checksum",
            &root,
            &bin,
            &[("ARCHIVE_MEMBER", member)],
        )?;
        assert!(prepare.ok(), "{}", prepare.text());
        if case == "checksum-mismatch" {
            fs::write(served.join("checksum"), format!("{:064}\n", 0))?;
        }
        if case == "partial-extraction" {
            // Extract real bytes, then simulate tar reporting a late error.
            fs::rename(bin.join("tar"), bin.join("fixture-tar"))?;
            stand_in(
                &bin,
                "tar",
                "fixture-tar \"$@\" || exit $?
                 echo 'fixture: extraction failed after writing files' >&2
                 exit 2",
            )?;
        }
        Ok((root, bin))
    }

    #[test]
    fn unix_receipt_requires_a_successful_archive_install() -> TestResult {
        for case in [
            "valid",
            "checksum-mismatch",
            "checksum-download-failed",
            "executable-missing",
            "partial-extraction",
        ] {
            let (root, bin) = archive_fixture(case)?;
            fs::create_dir(root.join("docs"))?;
            fs::write(root.join("docs/QUICKSTART.md"), QUICKSTART)?;
            let extract = bash(
                &run_block(WORKFLOW, "Extract the documented snippets")?,
                &root,
                &bin,
                &[],
            )?;
            assert!(extract.ok(), "{}", extract.text());
            let install = bash(
                &run_block(
                    WORKFLOW,
                    "Install with the documented snippet (Linux and macOS)",
                )?,
                &root,
                &bin,
                &[
                    ("CASE", case),
                    ("VERSION", "0.10.0"),
                    ("GITHUB_OUTPUT", "output"),
                ],
            )?;
            let timing = if install.ok() {
                fs::read_to_string(root.join("bin-test/output"))?
            } else {
                String::new()
            };
            let (_, seconds) = timing.trim().split_once('=').unwrap_or(("", ""));
            let receipt = bash(
                &run_block(WORKFLOW, "Record the archive cell for the install receipt")?,
                &root,
                &bin,
                &[
                    ("OS_LABEL", "test-host"),
                    ("OUTCOME", if install.ok() { "success" } else { "failure" }),
                    ("SECONDS_TO_INSTALL", seconds),
                    ("VERSION", "0.10.0"),
                ],
            )?;
            assert!(receipt.ok(), "{}", receipt.text());
            let cell = fs::read_to_string(root.join("runner-temp/cell/cell.json"))?;
            let valid = case == "valid";
            let expected = if valid { "works" } else { "failed" };
            assert!(
                cell.contains(&format!("\"status\":\"{expected}\"")),
                "{case}: {cell}\n{}",
                install.text()
            );
            assert_eq!(install.ok(), valid, "{case}: {}", install.text());
            assert_eq!(root.join("archive.called").exists(), valid, "{case}");
            assert!(
                !root.join("ambient.called").exists(),
                "{case} ran ambient ripr"
            );
            assert_eq!(
                root.join("bin-test/ripr-bin/ripr").is_file(),
                valid || case == "partial-extraction",
                "{case}"
            );
            if case == "partial-extraction" {
                assert!(
                    install
                        .text()
                        .contains("extraction failed after writing files"),
                    "{}",
                    install.text()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn readme_does_not_analyze_with_a_stale_or_ambient_install() -> TestResult {
        let (_, section) = README
            .split_once("\n## The first useful run\n")
            .ok_or("README is missing its first useful run")?;
        let fence = "\x60\x60\x60";
        let (_, snippet) = section
            .split_once(&format!("\n{fence}bash\n"))
            .ok_or("README is missing its archive install snippet")?;
        let (snippet, _) = snippet
            .split_once(&format!("\n{fence}"))
            .ok_or("README archive install snippet is not closed")?;
        for case in [
            "valid",
            "checksum-mismatch",
            "checksum-download-failed",
            "executable-missing",
            "partial-extraction",
        ] {
            let (root, bin) = archive_fixture(case)?;
            if case == "checksum-download-failed" {
                fs::copy(
                    root.join("served/checksum"),
                    root.join("ripr-server-v0.10.0-x86_64-unknown-linux-gnu.tar.gz.sha256"),
                )?;
            }
            let install = bash(
                &format!("set +e\n{snippet}"),
                &root,
                &bin,
                &[("CASE", case)],
            )?;
            let valid = case == "valid";
            assert_eq!(install.ok(), valid, "{case}: {}", install.text());
            assert_eq!(root.join("archive.called").exists(), valid, "{case}");
            assert!(
                !root.join("ambient.called").exists(),
                "{case} ran ambient ripr"
            );
            assert_eq!(
                root.join("ripr-bin/ripr").is_file(),
                valid || case == "partial-extraction",
                "{case}"
            );
            if case == "partial-extraction" {
                assert!(
                    install
                        .text()
                        .contains("extraction failed after writing files"),
                    "{}",
                    install.text()
                );
            }
        }
        Ok(())
    }
}
