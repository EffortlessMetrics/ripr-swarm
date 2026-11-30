//! Explicit full-history subject binding shared by the two product judges.
//! Native dispatch identity remains H; the judged checkout is admitted P.
//! This validates the supplied subject, not admission authority or live state.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const JSON_KEY: &str = "RIPR_QUALIFICATION_SUBJECT_JSON";
const IDENTITY_KEY: &str = "RIPR_QUALIFICATION_SUBJECT_IDENTITY";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Subject {
    pub base: String,
    pub head: String,
    pub merge: String,
    pub tree: String,
}

fn required<'a>(value: &'a serde_json::Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("explicit qualification is missing string {key}"))
}

fn full_sha(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A native dispatch must identify its mode before the no-subject fallback.
/// Local leftovers stay local; lost history metadata cannot select maintenance.
pub(crate) fn from_lookup(
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Subject>, String> {
    let json = lookup(JSON_KEY).filter(|value| !value.is_empty());
    let identity = lookup(IDENTITY_KEY).filter(|value| !value.is_empty());
    let dispatch = lookup("GITHUB_EVENT_NAME").as_deref() == Some("workflow_dispatch");
    let native_dispatch = dispatch && lookup("GITHUB_ACTIONS").as_deref() == Some("true");
    let event_path = lookup("GITHUB_EVENT_PATH").filter(|value| !value.is_empty());
    let payload = if dispatch
        && (native_dispatch || json.is_some() || identity.is_some() || event_path.is_some())
    {
        let path = event_path
            .ok_or("workflow_dispatch requires GITHUB_EVENT_PATH before selecting policy mode")?;
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("read explicit qualification event: {error}"))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("parse explicit qualification event: {error}"))?;
        if !value.is_object() {
            return Err("workflow_dispatch requires an object event payload".into());
        }
        Some(value)
    } else {
        None
    };
    let mode = payload
        .as_ref()
        .and_then(|value| value.pointer("/inputs/mode"))
        .and_then(serde_json::Value::as_str);
    let requested = mode == Some("history-sync");
    if native_dispatch
        && !requested
        && lookup("GITHUB_REF").as_deref() != Some("refs/heads/main")
        && mode != Some("pr-admission")
    {
        return Err(
            "non-main workflow_dispatch lacks a recognized explicit PR request mode".into(),
        );
    }
    if json.is_none() && identity.is_none() && !requested {
        return Ok(None);
    }
    let (Some(json), Some(identity)) = (json, identity) else {
        return Err("explicit history qualification requires both subject JSON and identity; refusing ordinary evaluation".into());
    };
    if lookup("GITHUB_ACTIONS").as_deref() != Some("true") || !dispatch {
        return Err(
            "explicit history qualification requires the real GitHub workflow_dispatch event"
                .into(),
        );
    }
    let payload = payload.ok_or("explicit history qualification requires GITHUB_EVENT_PATH")?;
    parse(&json, &identity, &payload, lookup).map(Some)
}

fn parse(
    json: &str,
    identity: &str,
    payload: &serde_json::Value,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Subject, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("invalid explicit qualification subject: {error}"))?;
    let object = value
        .as_object()
        .ok_or("explicit qualification subject must be an object")?;
    const FIELDS: &[&str] = &[
        "version",
        "repository",
        "repository_id",
        "pr_id",
        "pr_number",
        "destination_repository_id",
        "destination_ref",
        "head",
        "base",
        "merge",
        "tree",
        "parents",
        "workflow_generation",
        "request_kind",
        "request_ref",
    ];
    if object.len() != FIELDS.len()
        || FIELDS.iter().any(|key| !object.contains_key(*key))
        || value["version"].as_u64() != Some(2)
        || required(&value, "request_kind")? != "history-sync"
    {
        return Err("unknown or partial explicit history qualification subject".into());
    }
    let subject = Subject {
        base: required(&value, "base")?.into(),
        head: required(&value, "head")?.into(),
        merge: required(&value, "merge")?.into(),
        tree: required(&value, "tree")?.into(),
    };
    let generation = required(&value, "workflow_generation")?;
    if [&subject.base, &subject.head, &subject.merge, &subject.tree]
        .iter()
        .any(|sha| !full_sha(sha, 40))
        || !full_sha(generation, 40)
        || !full_sha(identity, 64)
        || value["parents"] != serde_json::json!([subject.base, subject.head])
    {
        return Err("explicit qualification has invalid commit/tree/parent identities".into());
    }
    let repository = required(&value, "repository")?;
    let repository_id = required(&value, "repository_id")?;
    let reference = required(&value, "request_ref")?;
    let number = value["pr_number"]
        .as_u64()
        .filter(|number| (1..=9_999_999_999).contains(number))
        .ok_or("explicit qualification has an invalid PR number")?;
    required(&value, "pr_id")?;
    if !matches!(
        repository,
        "EffortlessMetrics/ripr" | "EffortlessMetrics/ripr-swarm"
    ) || required(&value, "destination_repository_id")? != repository_id
        || required(&value, "destination_ref")? != "refs/heads/main"
        || !reference.starts_with("refs/heads/")
        || reference == "refs/heads/"
        || reference == "refs/heads/main"
        || reference.chars().any(char::is_whitespace)
        || lookup("GITHUB_REPOSITORY").as_deref() != Some(repository)
        || lookup("GITHUB_REF").as_deref() != Some(reference)
        || lookup("GITHUB_SHA").as_deref() != Some(subject.head.as_str())
        || generation != subject.head
        || lookup("GITHUB_WORKFLOW_SHA").as_deref() != Some(generation)
        || lookup("GITHUB_WORKFLOW_REF").as_deref()
            != Some(format!("{repository}/.github/workflows/routed-rust.yml@{reference}").as_str())
        || payload
            .pointer("/repository/full_name")
            .and_then(serde_json::Value::as_str)
            != Some(repository)
        || payload
            .pointer("/repository/node_id")
            .and_then(serde_json::Value::as_str)
            != Some(repository_id)
        || payload
            .pointer("/inputs/mode")
            .and_then(serde_json::Value::as_str)
            != Some("history-sync")
        || payload
            .pointer("/inputs/pr_number")
            .and_then(serde_json::Value::as_str)
            != Some(number.to_string().as_str())
        || payload
            .pointer("/inputs/expected_head")
            .and_then(serde_json::Value::as_str)
            != Some(subject.head.as_str())
    {
        return Err("explicit qualification does not bind the native history request/repository/head/ref/workflow".into());
    }
    // All accepted values are scalars or the two-string parents array. Sorting
    // this closed map therefore matches jq -cS recursively, including UTF-8.
    let sorted: BTreeMap<_, _> = object.iter().collect();
    let canonical = serde_json::to_vec(&sorted).map_err(|error| error.to_string())?;
    if json.as_bytes() != canonical {
        return Err(
            "explicit qualification subject JSON is not canonical (including duplicate fields)"
                .into(),
        );
    }
    if Sha256::digest(canonical)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        != identity
    {
        return Err(
            "explicit qualification subject digest does not match its canonical JSON".into(),
        );
    }
    Ok(subject)
}

impl Subject {
    /// Git stays owned by each existing caller. A trusted B matcher invoked
    /// with --tree validates that path's P checkout, not its own source cwd.
    pub(crate) fn verify_checkout(
        &self,
        git: &dyn Fn(&[&str]) -> Result<String, String>,
    ) -> Result<(), String> {
        let checkout = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        let tree = git(&["rev-parse", "--verify", &format!("{}^{{tree}}", self.merge)])?;
        let parents = git(&["show", "-s", "--format=%P", &self.merge])?;
        if checkout.trim() != self.merge
            || tree.trim() != self.tree
            || parents.trim() != format!("{} {}", self.base, self.head)
        {
            return Err("explicit qualification checkout/tree/ordered parents differ from admitted P/T/[B,H]".into());
        }
        for parent in [&self.base, &self.head] {
            if git(&["rev-parse", "--verify", &format!("{parent}^{{commit}}")])?.trim() != parent {
                return Err("explicit qualification parent is not a readable exact commit".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::path::Path;

    pub(crate) fn environment(
        root: &Path,
        base: &str,
        head: &str,
        merge: &str,
        tree: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        let repository = "EffortlessMetrics/ripr-swarm";
        let reference = "refs/heads/history-fixture";
        let payload = serde_json::json!({
            "repository": {"full_name": repository, "node_id": "R_fixture"},
            "inputs": {"mode": "history-sync", "pr_number": "123", "expected_head": head}
        });
        let event_path = root.join("qualification-event.json");
        std::fs::write(&event_path, payload.to_string()).map_err(|error| error.to_string())?;
        let subject = serde_json::json!({"version": 2, "repository": repository,
            "repository_id": "R_fixture", "pr_id": "PR_fixture", "pr_number": 123,
            "destination_repository_id": "R_fixture", "destination_ref": "refs/heads/main",
            "base": base, "head": head, "merge": merge, "tree": tree, "parents": [base,head],
            "workflow_generation": head, "request_kind": "history-sync", "request_ref": reference});
        let mut values = BTreeMap::from([
            ("GITHUB_ACTIONS".into(), "true".into()),
            ("GITHUB_EVENT_NAME".into(), "workflow_dispatch".into()),
            (
                "GITHUB_EVENT_PATH".into(),
                event_path.to_string_lossy().into_owned(),
            ),
            ("GITHUB_REPOSITORY".into(), repository.into()),
            ("GITHUB_SHA".into(), head.into()),
            ("GITHUB_REF".into(), reference.into()),
            ("GITHUB_WORKFLOW_SHA".into(), head.into()),
            (
                "GITHUB_WORKFLOW_REF".into(),
                format!("{repository}/.github/workflows/routed-rust.yml@{reference}"),
            ),
        ]);
        set_subject(&mut values, &subject)?;
        Ok(values)
    }

    pub(crate) fn set_subject(
        values: &mut BTreeMap<String, String>,
        subject: &serde_json::Value,
    ) -> Result<(), String> {
        let object = subject
            .as_object()
            .ok_or("fixture subject must be an object")?;
        let sorted: BTreeMap<_, _> = object.iter().collect();
        let json = serde_json::to_string(&sorted).map_err(|error| error.to_string())?;
        values.insert(
            IDENTITY_KEY.into(),
            Sha256::digest(json.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        );
        values.insert(JSON_KEY.into(), json);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_history_canonical_utf8_matches_the_producer_protocol() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-subject-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        let mut values = test_support::environment(
            &root,
            &"a".repeat(40),
            &"b".repeat(40),
            &"c".repeat(40),
            &"d".repeat(40),
        )?;
        let mut subject: serde_json::Value =
            serde_json::from_str(&values[JSON_KEY]).map_err(|error| error.to_string())?;
        let reference = "refs/heads/histoire-é";
        subject["request_ref"] = serde_json::json!(reference);
        values.insert("GITHUB_REF".into(), reference.into());
        values.insert(
            "GITHUB_WORKFLOW_REF".into(),
            format!("EffortlessMetrics/ripr-swarm/.github/workflows/routed-rust.yml@{reference}"),
        );
        test_support::set_subject(&mut values, &subject)?;
        // Independently calculated from Python ensure_ascii=False and jq -cS;
        // the fixed vector catches a jointly wrong serializer/hash oracle.
        assert_eq!(
            values[IDENTITY_KEY],
            "b1eef86f3e50b321e386f3ae5b34f556138714a0e5b466c38a1b73fcffe75c73"
        );
        assert!(from_lookup(&|key| values.get(key).cloned())?.is_some());
        assert_eq!(values["GITHUB_EVENT_NAME"], "workflow_dispatch");
        assert_eq!(values["GITHUB_SHA"], "b".repeat(40));
        values.insert(JSON_KEY.into(), values[JSON_KEY].replace('é', "\\u00e9"));
        assert!(
            from_lookup(&|key| values.get(key).cloned()).is_err(),
            "equivalent but noncanonical bytes must refuse"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }
}
