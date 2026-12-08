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

fn compare(first: &Value, last: &Value, pr: &Value) -> Result<(), String> {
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
    if ids != [base, head] {
        return Err(format!(
            "stale or invalid merge preview {sha} has observed parents [{}]; expected destination {base} then candidate {head}",
            ids.join(", ")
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

    #[test]
    fn reproduces_hosted_stale_and_refreshed_parent_pairs() -> Result<(), String> {
        let stale = snapshot(
            "f97da1736c58a9262a1cdcf513c374c753df40f5",
            OLD_BASE,
            OLD_HEAD,
        );
        let failure = compare(&stale, &stale, &stale["pullRequest"])
            .err()
            .ok_or("stale preview accepted")?;
        for sha in [OLD_BASE, BASE, OLD_HEAD] {
            assert!(failure.contains(sha));
        }
        let fresh = snapshot(PREVIEW, BASE, HEAD);
        compare(&fresh, &fresh, &fresh["pullRequest"])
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
            assert!(compare(&snapshot, &snapshot, &snapshot["pullRequest"]).is_err());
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
            assert!(compare(&snapshot, &moved, pr).is_err_and(|e| e.contains("changed during")));
        }
        let mut moved_pr = pr.clone();
        moved_pr["headRefOid"] = json!(OLD_HEAD);
        assert!(
            compare(&snapshot, &snapshot, &moved_pr).is_err_and(|e| e.contains("changed during"))
        );
        let mut absent = snapshot.clone();
        absent["object"] = Value::Null;
        assert!(compare(&absent, &absent, pr).is_err_and(|e| e.contains("preview unavailable")));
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
