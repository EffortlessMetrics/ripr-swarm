//! Native no-network controls of the actual upload process consumer. A
//! fixture program stands in for curl; nothing reaches a registry.

use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const TOKEN: &str = "fixture-value-never-a-real-credential";

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn transfer(body: &str) -> Result<(Root, PathBuf), String> {
    let root = Root(crate::tests::temp_dir("crates-io-upload-process"));
    let path = root.0.join("curl");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{dir}/argv\"\nenv > \"{dir}/env\"\ncat > \"{dir}/stdin\"\n{body}\n",
        dir = root.0.display()
    );
    fs::write(&path, script).map_err(|error| error.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    Ok((root, path))
}

fn budget() -> ByteCaptureBudget {
    ByteCaptureBudget {
        timeout: Duration::from_secs(10),
        stdout_bytes: 4096,
        stderr_bytes: 4096,
    }
}

#[test]
fn upload_sends_exact_stdin_with_the_credential_only_in_the_child_environment() -> Result<(), String>
{
    let payload: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
    let (root, curl) = transfer(r#"printf '{"warnings":{}}200'"#)?;
    put_with(&curl, &root.0, TOKEN, &payload, budget())?;
    assert_eq!(
        fs::read(root.0.join("stdin")).map_err(|error| error.to_string())?,
        payload
    );
    let argv = fs::read_to_string(root.0.join("argv")).map_err(|error| error.to_string())?;
    assert!(!argv.contains(TOKEN), "credential in argv");
    assert_eq!(argv.lines().next(), Some("--disable"));
    assert_eq!(argv.lines().last(), Some(PUBLISH_URL));
    for required in [
        "--data-binary\n@-\n",
        "--request\nPUT\n",
        "--max-redirs\n0\n",
    ] {
        assert!(argv.contains(required), "{required}");
    }
    for forbidden in ["--retry", "--location", "--netrc", "--insecure", "--config"] {
        assert!(!argv.lines().any(|arg| arg == forbidden), "{forbidden}");
    }
    let env = fs::read_to_string(root.0.join("env")).map_err(|error| error.to_string())?;
    assert!(env.contains(&format!("{TOKEN_VARIABLE}={TOKEN}")));
    for ambient in ["HOME=", "CARGO_REGISTRY_TOKEN=", "GH_TOKEN=", "\nPATH="] {
        assert!(!env.contains(ambient), "{ambient} reached the child");
    }
    Ok(())
}

#[test]
fn only_http_200_is_a_reported_upload() -> Result<(), String> {
    for (body, expected) in [
        (
            r#"printf '{"errors":[{"detail":"crate version `0.7.3` is already uploaded"}]}400'"#,
            "crates.io answered HTTP 400: crate version `0.7.3` is already uploaded; the outcome is unknown until a fresh read",
        ),
        (
            "printf '<html>busy</html>503'",
            "crates.io answered HTTP 503; the outcome is unknown until a fresh read",
        ),
        ("printf partial; exit 28", UNKNOWN),
        ("printf 'no status'", UNKNOWN),
        ("sleep 30", UNKNOWN),
    ] {
        let (root, curl) = transfer(body)?;
        let short = ByteCaptureBudget {
            timeout: Duration::from_secs(2),
            ..budget()
        };
        assert_eq!(
            put_with(&curl, &root.0, TOKEN, b"payload", short),
            Err(expected.to_string()),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn malformed_credentials_are_refused_before_any_process() -> Result<(), String> {
    for token in ["", "two words", "line\nbreak"] {
        assert!(
            CurlPut::new(token.to_string())
                .is_err_and(|error| error == "the publication credential is empty or malformed")
        );
    }
    CurlPut::new(TOKEN.to_string()).map(|_upload| ())
}
