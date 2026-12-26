//! Observe the published merge ref and live destination on either side of the PR reads.
use super::{Finding, gh, is_full_sha};
use serde_json::Value;

const QUERY: &str = "query($owner:String!,$repo:String!,$number:Int!,$ref:String!){
  repository(owner:$owner,name:$repo){
    pullRequest(number:$number){state baseRefName baseRef{target{oid}} headRefOid}
    object(expression:$ref){oid ... on Commit{parents(first:3){nodes{oid}}}}
  }
}";

pub(super) fn read(number: u64) -> Result<Value, String> {
    let raw = gh(&[
        "api",
        "graphql",
        "-F",
        "owner={owner}",
        "-F",
        "repo={repo}",
        "-F",
        &format!("number={number}"),
        "-f",
        &format!("ref=refs/pull/{number}/merge"),
        "-f",
        &format!("query={QUERY}"),
    ])?;
    let response: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if response.get("errors").is_some() {
        return Err("GitHub reported a GraphQL error".into());
    }
    Ok(response["data"]["repository"].clone())
}

fn oid(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| is_full_sha(s))
        .ok_or_else(|| "missing or malformed commit ID".into())
}

/// Whether `commit` is a commit on the base branch, read the way the hosted
/// admission reads it (#17147): one compare of the commit against the base
/// branch tip, where `ahead` and `identical` mean the commit is on the
/// branch and `behind` or `diverged` mean it is not.
fn commit_on_base_branch(base_tip: &str, commit: &str) -> Result<bool, String> {
    let status = gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/compare/{commit}...{base_tip}"),
        "--jq",
        ".status",
    ])?;
    match status.trim() {
        "ahead" | "identical" => Ok(true),
        "behind" | "diverged" => Ok(false),
        other => Err(format!(
            "base comparison unavailable for {commit} against {base_tip}: {other}"
        )),
    }
}

fn compare(
    first: &Value,
    last: &Value,
    pr: &Value,
    on_base_branch: &dyn Fn(&str, &str) -> Result<bool, String>,
) -> Result<(), String> {
    let observed = &last["pullRequest"];
    if first != last {
        for (name, path) in [
            ("PR state", "/pullRequest/state"),
            ("destination branch", "/pullRequest/baseRefName"),
            ("destination tip", "/pullRequest/baseRef/target/oid"),
            ("candidate head", "/pullRequest/headRefOid"),
            ("merge preview", "/object/oid"),
        ] {
            let before = first.pointer(path);
            let after = last.pointer(path);
            if before != after {
                return Err(format!(
                    "{name} changed during the check: {} -> {}",
                    before.and_then(Value::as_str).unwrap_or("unavailable"),
                    after.and_then(Value::as_str).unwrap_or("unavailable")
                ));
            }
        }
        return Err("merge preview data changed during the check".into());
    }
    if observed["state"] != "OPEN" {
        return Err("open PR identity unavailable (PR may be closed)".into());
    }
    let base = oid(&observed["baseRef"]["target"]["oid"])
        .map_err(|e| format!("destination unavailable: {e}"))?;
    let head = oid(&observed["headRefOid"]).map_err(|e| format!("candidate unavailable: {e}"))?;
    if observed["baseRefName"].as_str().is_none()
        || pr["baseRefName"].as_str().is_none()
        || !pr["headRefOid"].as_str().is_some_and(is_full_sha)
    {
        return Err("candidate or destination identity unavailable".into());
    }
    if observed["baseRefName"] != pr["baseRefName"] || observed["headRefOid"] != pr["headRefOid"] {
        return Err("candidate or destination changed during the check".into());
    }
    let preview = &last["object"];
    let sha = oid(&preview["oid"]).map_err(|e| format!("merge preview unavailable: {e}"))?;
    let parents = preview["parents"]["nodes"]
        .as_array()
        .ok_or("merge preview parents unavailable")?;
    let ids = parents
        .iter()
        .map(|parent| oid(&parent["oid"]))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("merge preview parents unavailable: {e}"))?;
    if ids.len() != 2 {
        return Err(format!(
            "stale or invalid merge preview {sha} has {} parents; expected a destination parent then the candidate parent",
            ids.len()
        ));
    }
    let (destination, candidate) = (ids[0], ids[1]);
    if candidate != head {
        return Err(format!(
            "stale or invalid merge preview {sha} names candidate {candidate}, not the pull request head {head}"
        ));
    }
    // The first parent is the base the preview was minted against. GitHub
    // does not re-mint that preview when the base branch moves, so for
    // every pull request whose head predates the newest landing it names a
    // former tip of the base branch. The preview is therefore compared as a
    // commit ON the base branch, not as the live base tip (#18733): a
    // preview minted against a former tip is still the merge this pull
    // request names, and the hosted admission accepts exactly these.
    if destination != base && !on_base_branch(base, destination)? {
        return Err(format!(
            "stale or invalid merge preview {sha} names destination {destination}, which is not a commit on the {base} base branch"
        ));
    }
    Ok(())
}

pub(super) fn finding(
    number: u64,
    first: Result<Value, String>,
    last: Result<Value, String>,
    pr: &Value,
) -> Option<Finding> {
    let compare_reads = || {
        compare(
            &first.map_err(|e| format!("initial preview read unavailable: {e}"))?,
            &last.map_err(|e| format!("final preview read unavailable: {e}"))?,
            pr,
            &commit_on_base_branch,
        )
    };
    compare_reads().err().map(|problem| Finding {
        gate: "preview_parents",
        problem: problem.split_whitespace().collect::<Vec<_>>().join(" "),
        remediation: format!("inspect `gh api repos/{{owner}}/{{repo}}/git/ref/pull/{number}/merge`, then retry `cargo xtask pr-ready --pr {number}` before requesting hosted admission"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // #17355, hosted run 48126663421 and refreshed receipt 7526495684.
    const BASE: &str = "cf1f3f0bff34e3ce4f7962b6fa8c3c3be6013488";
    const OLD_BASE: &str = "246c57bfc1ba17ec4f840a2d3669a7ae5ccd13b4";
    const OLD_HEAD: &str = "47709db4c8cd789039fbb8fdcb6df6832a14c109";
    const HEAD: &str = "eb5fcbc9bed74953141fc5727e66e6c0a3731cbe";
    const PREVIEW: &str = "6d880e0c28481b73f19702f0bba5f739d79323d4";

    fn snapshot(preview: &str, parent: &str, head: &str) -> Value {
        json!({"pullRequest":{"state":"OPEN","baseRefName":"main","baseRef":{"target":{"oid":BASE}},"headRefOid":head},
               "object":{"oid":preview,"parents":{"nodes":[{"oid":parent},{"oid":head}]}}})
    }

    /// The base branch history the stubbed comparison reports: the current
    /// tip and the former tip the preview was minted against.
    fn probe(_base_tip: &str, commit: &str) -> Result<bool, String> {
        Ok(matches!(commit, BASE | OLD_BASE))
    }

    /// #18733: GitHub does not re-mint a merge preview when the base branch
    /// moves, so the first parent names a former tip of the base branch for
    /// every pull request whose head predates the newest landing. Such a
    /// preview is the merge the pull request names, and the hosted admission
    /// accepts it after #17147.
    #[test]
    fn accepts_a_preview_minted_against_a_former_base_tip() -> Result<(), String> {
        let stale = snapshot(PREVIEW, OLD_BASE, HEAD);
        compare(&stale, &stale, &stale["pullRequest"], &probe)
    }

    #[test]
    fn refuses_a_preview_whose_destination_is_not_on_the_base_branch() -> Result<(), String> {
        let mut snapshot = snapshot(PREVIEW, OLD_HEAD, HEAD);
        snapshot["object"]["parents"]["nodes"] = [json!({"oid": OLD_HEAD}), json!({"oid": HEAD})]
            .into_iter()
            .collect();
        let failure = compare(&snapshot, &snapshot, &snapshot["pullRequest"], &probe)
            .err()
            .ok_or("a destination off the base branch was accepted")?;
        assert!(failure.contains(OLD_HEAD));
        assert!(failure.contains(BASE));
        Ok(())
    }

    #[test]
    fn refuses_an_unreadable_base_comparison() -> Result<(), String> {
        let snapshot = snapshot(PREVIEW, OLD_BASE, HEAD);
        let failure = compare(&snapshot, &snapshot, &snapshot["pullRequest"], &|_, _| {
            Err("base comparison unavailable".to_string())
        })
        .err()
        .ok_or("an unreadable base comparison was accepted")?;
        assert!(failure.contains("base comparison unavailable"));
        Ok(())
    }

    #[test]
    fn requires_exact_order_count_and_full_ids() {
        let mut snapshot = snapshot(PREVIEW, BASE, HEAD);
        for parents in [
            &[HEAD, BASE][..],
            &[BASE, OLD_HEAD],
            &[BASE],
            &[BASE, HEAD, OLD_HEAD],
            &["cf1f3f0b", HEAD],
        ] {
            snapshot["object"]["parents"]["nodes"] =
                parents.iter().map(|p| json!({"oid":p})).collect();
            assert!(compare(&snapshot, &snapshot, &snapshot["pullRequest"], &probe).is_err());
        }
    }

    #[test]
    fn classifies_moving_and_unavailable_observations() -> Result<(), String> {
        let snapshot = snapshot(PREVIEW, BASE, HEAD);
        let pr = &snapshot["pullRequest"];
        for path in [
            "/object/oid",
            "/pullRequest/baseRef/target/oid",
            "/pullRequest/headRefOid",
            "/pullRequest/baseRefName",
        ] {
            let mut moved = snapshot.clone();
            *moved.pointer_mut(path).ok_or("missing fixture field")? = json!(OLD_HEAD);
            assert!(
                compare(&snapshot, &moved, pr, &probe).is_err_and(|e| e.contains("changed during"))
            );
        }
        let mut moved_pr = pr.clone();
        moved_pr["headRefOid"] = json!(OLD_HEAD);
        assert!(
            compare(&snapshot, &snapshot, &moved_pr, &probe)
                .is_err_and(|e| e.contains("changed during"))
        );
        let mut absent = snapshot.clone();
        absent["object"] = Value::Null;
        assert!(
            compare(&absent, &absent, pr, &probe).is_err_and(|e| e.contains("preview unavailable"))
        );
        let refused = finding(17355, Ok(snapshot.clone()), Err("API failure".into()), pr)
            .ok_or("API failure accepted")?;
        assert!(refused.problem.contains("final preview read unavailable"));
        assert!(
            refused
                .remediation
                .contains("cargo xtask pr-ready --pr 17355")
        );
        Ok(())
    }
}
