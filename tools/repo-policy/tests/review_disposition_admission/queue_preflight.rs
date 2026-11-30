//! #14926: review every member of an admitted group before product proof starts.
const WORKFLOW: &str = include_str!("../../../../.github/workflows/routed-rust.yml");
const REVIEW: &str = "Require source review disposition at request time";
const THREADS: &str = "Refuse unresolved review threads at request time";
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn admission_step(name: &str) -> TestResult<String> {
    let (_, jobs) = WORKFLOW
        .split_once("\n  admission:\n")
        .ok_or("missing admission job")?;
    let admission = jobs
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("    "))
        .collect::<Vec<_>>()
        .join("\n");
    let marker = format!("name: {name}\n");
    let mut matches = admission
        .split("\n      - ")
        .filter_map(|step| step.strip_prefix(&marker));
    let step = matches
        .next()
        .ok_or_else(|| format!("missing admission step {name}"))?;
    assert!(matches.next().is_none(), "duplicate admission step {name}");
    Ok(step.to_owned())
}

#[test]
fn both_request_guards_include_admitted_merge_groups() -> TestResult {
    for name in [REVIEW, THREADS] {
        let step = admission_step(name)?;
        let (metadata, _) = step
            .split_once("        run: |\n")
            .ok_or("literal run block required")?;
        for value in metadata
            .lines()
            .filter_map(|line| line.strip_prefix("        continue-on-error:"))
        {
            assert_eq!(value.trim(), "false", "{name} must propagate refusal");
        }
        let condition = metadata
            .lines()
            .find_map(|line| line.strip_prefix("        if: "))
            .ok_or_else(|| format!("missing if on {name}"))?;
        let events = condition
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(") && steps.candidate.outputs.status == 'admitted'"))
            .ok_or_else(|| format!("{name} must guard admitted requests: {condition}"))?;
        for event in [
            "github.event_name == 'merge_group'",
            "github.event_name == 'pull_request'",
        ] {
            assert!(
                events.split(" || ").any(|term| term == event),
                "{name}: {condition}"
            );
        }
        for binding in [
            "EVENT_NAME: ${{ github.event_name }}",
            "CONSTITUENTS: ${{ steps.entry.outputs.constituents }}",
        ] {
            assert!(
                metadata
                    .lines()
                    .any(|line| line.strip_prefix("          ") == Some(binding)),
                "{name}: {binding}"
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod replay {
    use super::*;
    use crate::{review, script};
    use serde_json::json;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Only the transport is replaced. An unknown request cannot reach GitHub.
    const FIXTURE_GH: &str = r#"#!/bin/sh
set -eu
case "$*" in
  "api --paginate repos/o/r/pulls/11/reviews?per_page=100") file=reviews-11 ;;
  "api --paginate repos/o/r/pulls/22/reviews?per_page=100") file=reviews-22 ;;
  "api repos/o/r/pulls/11"|"api repos/o/r/pulls/22") echo '{}'; exit 0 ;;
  "api graphql "*) case "$*" in
    *" -F number=11") file=threads-11 ;;
    *" -F number=22") file=threads-22 ;;
    *) exit 2 ;;
  esac ;;
  *) exit 2 ;;
esac
echo "$file" >> calls
cat "$file"
"#;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(
        root: &Path,
        name: &str,
        members: &str,
        expected_calls: &[&str],
    ) -> TestResult<std::process::Output> {
        fs::write(root.join("calls"), "")?;
        let step = admission_step(name)?;
        let (_, run) = step
            .split_once("        run: |\n")
            .ok_or("literal Bash step required")?;
        let body = run
            .lines()
            .take_while(|line| line.is_empty() || line.starts_with("          "))
            .map(|line| line.strip_prefix("          ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let paths = std::env::var_os("PATH").ok_or("missing PATH")?;
        let path = std::env::join_paths(
            std::iter::once(root.to_owned()).chain(std::env::split_paths(&paths)),
        )?;
        let output = Command::new("timeout")
            .args([
                "--kill-after=1s",
                "15s",
                "bash",
                "--noprofile",
                "--norc",
                "-e",
                "-c",
                &body,
            ])
            .current_dir(root)
            .env_clear()
            .env("PATH", path)
            .env("HOME", root)
            .env("REPOSITORY", "o/r")
            .env("EVENT_NAME", "merge_group")
            .env("CONSTITUENTS", members)
            .output()?;
        let calls = fs::read_to_string(root.join("calls"))?;
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            expected_calls,
            "{name}: {output:?}"
        );
        Ok(output)
    }

    fn thread_page(resolved: bool) -> String {
        json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
            "nodes":[{"isResolved":resolved,"comments":{"nodes":[{"url":"https://example.invalid/thread"}]}}],
            "pageInfo":{"hasNextPage":false,"endCursor":null}
        }}}}}).to_string()
    }

    #[test]
    fn current_reviews_admit_and_each_constituent_can_refuse_before_proof() -> TestResult {
        let path = std::env::temp_dir().join(format!("ripr-14926-{}", std::process::id()));
        fs::create_dir(&path)?;
        let scratch = Scratch(path);
        let root = &scratch.0;
        let trusted = root.join(".admission-trusted/.github/actions/pr-candidate-admission");
        fs::create_dir_all(&trusted)?;
        fs::copy(script()?, trusted.join("review_disposition.py"))?;
        fs::write(root.join("gh"), FIXTURE_GH)?;
        fs::set_permissions(root.join("gh"), fs::Permissions::from_mode(0o700))?;
        let first = "a".repeat(40);
        let second = "b".repeat(40);
        let members = json!([{"pr":11,"head":first},{"pr":22,"head":second}]).to_string();
        let ready = |head: &str| {
            json!([review(
                "reader",
                "COMMENTED",
                head,
                "2026-10-15T01:00:00Z",
                "SOURCE_REVIEW_READY"
            )])
            .to_string()
        };
        for (pr, head) in [(11, &first), (22, &second)] {
            fs::write(root.join(format!("reviews-{pr}")), ready(head))?;
            fs::write(root.join(format!("threads-{pr}")), thread_page(true))?;
        }
        let all_reviews = ["reviews-11", "reviews-22"];
        let all_threads = ["threads-11", "threads-22"];
        crate::expect_outcome(
            &run(root, REVIEW, &members, &all_reviews)?,
            true,
            "both heads reviewed",
        )?;
        let clear = run(root, THREADS, &members, &all_threads)?;
        assert!(
            clear.status.success()
                && !String::from_utf8_lossy(&clear.stdout).contains("::warning::"),
            "{clear:?}"
        );
        for (index, (pr, head)) in [(11, &first), (22, &second)].into_iter().enumerate() {
            let file = root.join(format!("reviews-{pr}"));
            fs::write(&file, ready(&"c".repeat(40)))?;
            let refused = run(root, REVIEW, &members, &all_reviews[..=index])?;
            crate::expect_outcome(&refused, false, "review expired on push")?;
            assert!(
                String::from_utf8(refused.stderr)?
                    .contains(&format!("no trusted review on head {head}"))
            );
            fs::write(file, ready(head))?;

            let file = root.join(format!("threads-{pr}"));
            fs::write(&file, thread_page(false))?;
            let refused = run(root, THREADS, &members, &all_threads[..=index])?;
            assert_eq!(refused.status.code(), Some(1), "{refused:?}");
            assert!(
                String::from_utf8(refused.stdout)?
                    .contains(&format!("PR #{pr} has 1 unresolved review thread"))
            );
            fs::write(file, thread_page(true))?;
        }
        Ok(())
    }
}
