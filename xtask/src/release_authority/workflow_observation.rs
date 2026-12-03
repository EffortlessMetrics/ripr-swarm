//! Runner observations for the source release controller (ripr#1646).
//!
//! The event verifier owns admission. This adapter supplies observations from
//! the runner and an independent, exact Actions attempt, rather than accepting
//! actor, event, workflow or continuation bytes as command-line assertions.

use serde_json::Value as Json;

use super::github_reader::{LiveReader, valid_repository_name};
use super::release_authorization_packet::is_git_object;
use super::{parse_plain_u64, read_bounded};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RunnerFacts {
    pub(super) repository: String,
    pub(super) repository_id: u64,
    pub(super) run_id: u64,
    pub(super) run_attempt: u64,
    pub(super) event_name: String,
    pub(super) actor_id: u64,
    pub(super) workflow_commit: String,
    pub(super) workflow_path: String,
    pub(super) head_commit: String,
    pub(super) payload: Json,
    pub(super) request: Option<Vec<u8>>,
}

impl RunnerFacts {
    pub(super) fn read() -> Result<Self, String> {
        Self::from_sources(
            |name| {
                std::env::var(name)
                    .map_err(|error| format!("runner did not supply {name}: {error}"))
            },
            read_bounded,
        )
    }

    fn from_sources(
        env: impl Fn(&str) -> Result<String, String>,
        read: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        if env("GITHUB_ACTIONS")? != "true"
            || env("GITHUB_SERVER_URL")? != "https://github.com"
            || env("GITHUB_API_URL")? != "https://api.github.com"
        {
            return Err("a github.com Actions runner is required".to_string());
        }
        let number = |name| {
            parse_plain_u64(&env(name)?)
                .filter(|number| *number > 0)
                .ok_or_else(|| format!("runner {name} is not a positive integer"))
        };
        let repository = env("GITHUB_REPOSITORY")?;
        if !valid_repository_name(&repository) {
            return Err("runner repository is malformed".to_string());
        }
        let workflow_commit = env("GITHUB_WORKFLOW_SHA")?;
        let head_commit = env("GITHUB_SHA")?;
        if !is_git_object(&workflow_commit) || !is_git_object(&head_commit) {
            return Err("runner commits are not full Git object ids".to_string());
        }
        let workflow_ref = env("GITHUB_WORKFLOW_REF")?;
        let prefix = format!("{repository}/");
        let workflow_path = workflow_ref
            .strip_prefix(&prefix)
            .and_then(|value| value.split_once('@'))
            .filter(|(path, reference)| {
                path.starts_with(".github/workflows/")
                    && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                    && reference.starts_with("refs/")
            })
            .map(|(path, _)| path.to_string())
            .ok_or("runner workflow ref does not name this repository's workflow")?;
        let event_name = env("GITHUB_EVENT_NAME")?;
        let payload_bytes = read(&env("GITHUB_EVENT_PATH")?)?;
        let payload: Json = serde_json::from_slice(&payload_bytes)
            .map_err(|error| format!("runner event payload is not JSON: {error}"))?;
        if !payload.is_object() {
            return Err("runner event payload is not an object".to_string());
        }
        // The continuation is delivered by the event itself. A caller cannot
        // substitute a local file containing the expected envelope.
        let request = match event_name.as_str() {
            "push" => None,
            "workflow_dispatch" => Some("/inputs/release_authorization"),
            "repository_dispatch" => Some("/client_payload/release_authorization"),
            _ => return Err("this event cannot carry release authority".to_string()),
        }
        .map(|pointer| {
            payload
                .pointer(pointer)
                .and_then(Json::as_str)
                .map(|text| text.as_bytes().to_vec())
                .ok_or_else(|| {
                    "event did not carry an exact release_authorization string".to_string()
                })
        })
        .transpose()?;
        Ok(Self {
            repository,
            repository_id: number("GITHUB_REPOSITORY_ID")?,
            run_id: number("GITHUB_RUN_ID")?,
            run_attempt: number("GITHUB_RUN_ATTEMPT")?,
            event_name,
            actor_id: number("GITHUB_ACTOR_ID")?,
            workflow_commit,
            workflow_path,
            head_commit,
            payload,
            request,
        })
    }

    pub(super) fn live_attempt(&self, reader: &LiveReader) -> Result<u64, String> {
        let run = reader.workflow_attempt(&self.repository, self.run_id, self.run_attempt)?;
        self.check_attempt(&run)
    }

    /// Returns the account that initiated this attempt. On a rerun this can
    /// differ from the original actor; the controller checks both executors.
    fn check_attempt(&self, run: &Json) -> Result<u64, String> {
        let path = run["path"].as_str().unwrap_or_default();
        let path = path.split_once('@').map_or(path, |(path, _)| path);
        if run["id"].as_u64() != Some(self.run_id)
            || run["run_attempt"].as_u64() != Some(self.run_attempt)
            || run["repository"]["id"].as_u64() != Some(self.repository_id)
            || run["repository"]["full_name"].as_str() != Some(self.repository.as_str())
            || run["head_repository"]["id"].as_u64() != Some(self.repository_id)
            || run["head_repository"]["full_name"].as_str() != Some(self.repository.as_str())
            || run["event"].as_str() != Some(self.event_name.as_str())
            || run["actor"]["id"].as_u64() != Some(self.actor_id)
            || run["head_sha"].as_str() != Some(self.head_commit.as_str())
            || path != self.workflow_path
            || run["status"].as_str() != Some("in_progress")
            || run.get("conclusion") != Some(&Json::Null)
        {
            return Err("live Actions attempt disagrees with the running workflow".to_string());
        }
        // This controller belongs to the top-level source workflow. A caller's
        // commit and a different reusable workflow are not interchangeable.
        if self.workflow_commit != self.head_commit {
            return Err("the controller is not running the source workflow commit".to_string());
        }
        run["triggering_actor"]["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| "live Actions attempt has no triggering account id".to_string())
    }
}

#[cfg(test)]
mod tests;
