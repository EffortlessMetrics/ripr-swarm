//! A preview-only pull request should put its changed line in the review
//! report, annotation and prepared summary, with no post to GitHub (#17926).
use super::replay::{git, ripr_with_env};
use serde_json::Value;
use std::{error::Error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn run(root: &Path, args: &[&str]) -> Result<String> {
    let out = ripr_with_env(
        root,
        args,
        &["GITHUB_EVENT_PATH", "RIPR_GATE_MODE"],
        &[
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_BASE_REF", "main"),
        ],
    )?;
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn preview_only_guidance_keeps_the_script_language_and_changed_line() -> Result<()> {
    for (extension, language, parameter) in [
        ("ts", "typescript", "total: number"),
        ("js", "javascript", "total"),
    ] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir(root.join("src"))?;
        fs::create_dir(root.join("tests"))?;
        fs::write(root.join(".gitignore"), "/target/\n")?;
        fs::write(
            root.join("package.json"),
            r#"{"type":"module","devDependencies":{"vitest":"4.1.11"}}"#,
        )?;
        let file = format!("src/discount.{extension}");
        let owner = format!(
            "export function discount({parameter}) {{\n  return total >= 100 ? 10 : 0;\n}}\n"
        );
        fs::write(root.join(&file), &owner)?;
        fs::write(
            root.join(format!("tests/discount.test.{extension}")),
            format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ discount }} from '../{file}';\nit('small order', () => {{\n  expect(discount(90)).toBe(0);\n}});\n"
            ),
        )?;
        git(root, &["init", "-q"])?;
        git(root, &["add", "."])?;
        git(root, &["commit", "-qm", "base"])?;
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
        fs::write(root.join(&file), owner.replace(">=", ">"))?;
        git(root, &["commit", "-qam", "move threshold"])?;

        let step = |name: &str| {
            run(
                root,
                &["reports", "ci-packet", "--root", ".", "--step", name],
            )
        };
        step("Run RIPR PR guidance report")?;
        let report = |path: &str| -> Result<Value> {
            Ok(serde_json::from_slice(&fs::read(
                root.join("target/ripr/review").join(path),
            )?)?)
        };
        let comments = report("comments.json")?;
        assert_eq!(
            comments["analysis_scope"]["scope"], "gap_ledger_artifact",
            "{file}"
        );
        let card = &comments["comments"][0];
        assert_eq!(card["language"], language, "{file}");
        assert_eq!(card["placement"]["path"], file);
        assert_eq!(card["placement"]["line"], 2);
        let annotations = step("Emit RIPR PR guidance annotations")?;
        assert!(
            annotations.contains(&format!(
                "file={file},line=2,title=RIPR targeted test guidance::"
            )),
            "{annotations}"
        );

        let head = comments["run_receipt"]["head_sha"]
            .as_str()
            .ok_or("expected the resolved commit")?;
        run(
            root,
            &[
                "pr-comments",
                "summary",
                "--root",
                ".",
                "--pull-request",
                "7",
                "--head-sha",
                head,
                "--run-url",
                "https://github.com/o/r/actions/runs/1",
            ],
        )?;
        let summary = report("summary/summary-request.json")?;
        let body = summary["body"].as_str().ok_or("missing summary body")?;
        assert!(body.contains(&format!("| `{file}:2` |")), "{body}");
    }
    Ok(())
}
