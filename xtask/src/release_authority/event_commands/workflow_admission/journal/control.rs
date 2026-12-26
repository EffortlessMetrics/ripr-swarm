//! Bounded control-account operations on the public GitHub API.
use crate::release_authority::github_reader::{CommentObservation, parse_comment};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

pub(super) struct ControlApi<'a> {
    program: &'a Path,
    token: &'a str,
}

impl<'a> ControlApi<'a> {
    pub(super) fn new(token: &'a str) -> Self {
        Self {
            program: Path::new("gh"),
            token,
        }
    }

    pub(super) fn account(&self) -> Result<(u64, String), String> {
        let user = self.request("GET", "user", None)?;
        let id = user["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or("no control account id")?;
        let login = user["login"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or("no control account login")?;
        Ok((id, login.to_string()))
    }

    pub(super) fn post_record(
        &self,
        repository: &str,
        issue: u64,
        body: &str,
    ) -> Result<CommentObservation, String> {
        let endpoint = format!("repos/{repository}/issues/{issue}/comments");
        let json = serde_json::to_vec(&json!({"body": body})).map_err(|error| error.to_string())?;
        let response = self.request("POST", &endpoint, Some(&json))?;
        parse_comment(&response, repository)
            .map_err(|_error| "journal POST did not return a complete comment".to_string())
    }

    fn request(&self, method: &str, endpoint: &str, body: Option<&[u8]>) -> Result<Value, String> {
        let mut args = vec![
            "api".into(),
            "--hostname".into(),
            "github.com".into(),
            "-X".into(),
            method.into(),
            endpoint.into(),
        ];
        if body.is_some() {
            args.extend(["--input".into(), "-".into()]);
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let path = std::env::var("PATH").map_err(|_error| "control process PATH is unavailable")?;
        let output = crate::run::capture_bytes_in_dir_with_input_clean_env_budget(
            self.program,
            &args,
            (Path::new("."), body),
            &[
                ("GH_TOKEN", self.token),
                ("GH_PROMPT_DISABLED", "1"),
                ("HOME", &home),
                ("PATH", &path),
            ],
            crate::run::ByteCaptureBudget {
                timeout: Duration::from_secs(30),
                stdout_bytes: 1024 * 1024,
                stderr_bytes: 64 * 1024,
            },
            "release journal control",
        )
        .map_err(|_error| "release journal control response is unavailable")?;
        if output.timed_out || !output.status.is_some_and(|status| status.success()) {
            return Err("release journal control response is unavailable".into());
        }
        serde_json::from_slice(&output.stdout)
            .map_err(|_error| "release journal control response is malformed".to_string())
    }
}

#[cfg(all(test, unix))]
mod tests;
