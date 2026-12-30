//! #21326: wrapping code in a block re-indents its lines. The wrapper is
//! reported, its unchanged body is not. Each case commits the two versions and
//! runs the real CLI on Git's own diff.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const TEST: &str = "import { expect, test } from 'vitest';
import { send } from './send';
test('sends', () => {
  expect(send(['a'], true)).toBeDefined();
});
";

const PLAIN: &str = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  for (const item of items) {
    if (item.length > 3) {
      sent.push(item.toUpperCase());
    }
    sent.push(item);
  }
  return sent;
}
";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let file = self.0.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {path}: {error}"))?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))
    }
}

/// The trimmed changed text of every finding, old-side ones marked `old:`.
fn findings(old: &str, new: &str) -> Result<Vec<String>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = Repo(std::env::temp_dir().join(format!(
        "ripr-ts-reindented-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    repo.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    repo.write(
        "package.json",
        "{\"devDependencies\":{\"vitest\":\"5.0.0\"}}\n",
    )?;
    repo.write("src/send.test.ts", TEST)?;
    repo.write("src/send.ts", old)?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "core.autocrlf", "false"],
        &["config", "commit.gpgsign", "false"],
        &["config", "user.name", "fixture"],
        &["config", "user.email", "fixture@example.invalid"],
        &["add", "-A"],
        &["commit", "-q", "-m", "base"],
    ] {
        fixture_git_ok(&repo.0, args)?;
    }
    repo.write("src/send.ts", new)?;
    fixture_git_ok(&repo.0, &["commit", "-q", "-am", "change"])?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .args(["check", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse json: {error}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    report["findings"]
        .as_array()
        .ok_or("findings is not an array")?
        .iter()
        .map(|finding| {
            let text = finding["probe"]["expression"]
                .as_str()
                .ok_or("finding has no expression")?
                .trim();
            let side = match finding["source_currentness"].as_str() {
                Some("candidate_current") => "",
                _ => "old: ",
            };
            Ok(format!("{side}{text}"))
        })
        .collect()
}

#[test]
fn a_new_condition_is_reported_without_the_body_it_wraps() -> Result<(), String> {
    let wrapped = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    for (const item of items) {
      if (item.length > 3) {
        sent.push(item.toUpperCase());
      }
      sent.push(item);
    }
  }
  return sent;
}
";
    assert_eq!(findings(PLAIN, wrapped)?, ["if (ready) {"]);
    // The reverse: removing the condition is one change on the old side.
    assert_eq!(findings(wrapped, PLAIN)?, ["old: if (ready) {"]);
    Ok(())
}

#[test]
fn a_header_that_spans_lines_still_answers_for_its_body() -> Result<(), String> {
    let wrapped = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (
    ready &&
    items.length < 100
  ) {
    for (const item of items) {
      if (item.length > 3) {
        sent.push(item.toUpperCase());
      }
      sent.push(item);
    }
  }
  return sent;
}
";
    let found = findings(PLAIN, wrapped)?;
    assert!(found.iter().any(|text| text.contains("ready")), "{found:?}");
    assert!(
        !found.iter().any(|text| text.contains("sent.push")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn an_edited_line_inside_the_wrapped_body_keeps_its_finding() -> Result<(), String> {
    let wrapped = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    for (const item of items) {
      if (item.length >= 3) {
        sent.push(item.toUpperCase());
      }
      sent.push(item);
    }
  }
  return sent;
}
";
    // The body of the edited `if` answers to a new condition, so its line is
    // kept too. The line after that `if` was only wrapped.
    let found = findings(PLAIN, wrapped)?;
    for kept in [
        "if (ready) {",
        "if (item.length >= 3) {",
        "sent.push(item.toUpperCase());",
    ] {
        assert!(found.contains(&kept.to_string()), "{kept}: {found:?}");
    }
    assert!(
        !found.iter().any(|text| text.ends_with("sent.push(item);")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_line_that_moves_between_unreported_blocks_keeps_its_finding() -> Result<(), String> {
    // Nothing else in this diff is a behavior line: only the closing brace
    // moved, and with it when the last push runs.
    let inside = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  for (const item of items) {
    if (item.length > 3) {
      sent.push(item.toUpperCase());
      sent.push(item);
    }
  }
  return sent;
}
";
    let found = findings(PLAIN, inside)?;
    assert!(found.contains(&"sent.push(item);".to_string()), "{found:?}");
    let back = findings(inside, PLAIN)?;
    assert!(back.contains(&"sent.push(item);".to_string()), "{back:?}");
    Ok(())
}

#[test]
fn a_new_else_answers_for_the_line_it_took() -> Result<(), String> {
    let before = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    sent.push('ready');
  }
  sent.push(items[0]);
  return sent;
}
";
    let after = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    sent.push('ready');
  } else {
    sent.push(items[0]);
  }
  return sent;
}
";
    assert_eq!(findings(before, after)?, ["} else {"]);
    let unbraced = "export function send(items: string[], ready: boolean): string[] {
  const sent: string[] = [];
  if (ready) {
    sent.push('ready');
  }
  else
    sent.push(items[0]);
  return sent;
}
";
    assert_eq!(findings(before, unbraced)?, ["else"]);
    Ok(())
}

#[test]
fn reindented_template_text_keeps_its_finding() -> Result<(), String> {
    let before = "export function send(items: string[], ready: boolean): string {
  const text = `
    total ${items.length}
  `;
  return text;
}
";
    let after = "export function send(items: string[], ready: boolean): string {
  if (ready) {
    const text = `
      total ${items.length}
    `;
    return text;
  }
  return '';
}
";
    let found = findings(before, after)?;
    assert!(
        found
            .iter()
            .any(|text| text.contains("total ${items.length}")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_line_in_a_replaced_handler_keeps_its_finding() -> Result<(), String> {
    // From zustand pull request 3583 (#21212): the handler was rewritten, and
    // no test there catches a change to its condition.
    let before = "export function send(items: string[], ready: boolean): Promise<void> {
  return Promise.resolve()
    .then(() => track(items))
    .catch((error: Error) => {
      if (ready) {
        return;
      }
      report(error);
    });
}
";
    let after = "export function send(items: string[], ready: boolean): Promise<void> {
  return Promise.resolve()
    .then(() => track(items))
    .then(
      () => undefined,
      (error: unknown) => {
        if (ready) {
          return;
        }
        report(error);
      },
    );
}
";
    let found = findings(before, after)?;
    for kept in ["if (ready) {", "report(error);"] {
        assert!(found.contains(&kept.to_string()), "{kept}: {found:?}");
    }
    Ok(())
}

/// The first line of the statement is only indented, and the change is
/// further down.
#[test]
fn a_wrapped_statement_with_an_edited_line_keeps_a_finding() -> Result<(), String> {
    let old = "export function send(items: string[], ready: boolean): string[] {
  if (
    items.length > 3 &&
    ready &&
    items[0]
  ) {
    return [];
  }
  return items;
}
";
    let wrap = |inner: &str| {
        format!(
            "export function send(items: string[], ready: boolean): string[] {{
  for (const _ of [1]) {{
    if (
      items.length > 3 &&
{inner}      items[0]
    ) {{
      return [];
    }}
  }}
  return items;
}}
"
        )
    };
    assert_eq!(
        findings(old, &wrap("      ready &&\n"))?,
        ["for (const _ of [1]) {"],
        "control, only indented"
    );
    for inner in ["      !ready &&\n", "      ready &&\n      items[1] &&\n"] {
        let edited = inner.lines().last().unwrap_or_default().trim();
        let reported = findings(old, &wrap(inner))?;
        assert!(
            reported.iter().any(|text| text.contains(edited)),
            "{edited}: {reported:?}"
        );
    }
    Ok(())
}
