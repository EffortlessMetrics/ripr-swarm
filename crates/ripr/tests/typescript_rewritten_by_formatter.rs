//! RIPR-SPEC-0348 Rule 11 (#23485): TypeScript lines that only `prettier` or a
//! style rule rewrote give no finding, and a real change beside them keeps its own.
#![cfg(feature = "lang-typescript")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use std::path::PathBuf;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The new-side lines with a finding after `old` became `new`, in a diff that
/// replaces the whole file. A finding on a removed line counts as line 0.
fn lines_with_a_finding(name: &str, old: &str, new: &str) -> Result<Vec<usize>, String> {
    let root = TempRoot(
        std::env::temp_dir().join(format!("ripr-ts-format-{name}-{}", std::process::id())),
    );
    std::fs::create_dir_all(&root.0).map_err(|error| error.to_string())?;
    let side = |mark: char, text: &str| -> String {
        text.lines().map(|line| format!("{mark}{line}\n")).collect()
    };
    let diff = format!(
        "diff --git a/app.ts b/app.ts\n--- a/app.ts\n+++ b/app.ts\n@@ -1,{} +1,{} @@\n{}{}",
        old.lines().count(),
        new.lines().count(),
        side('-', old),
        side('+', new)
    );
    for (path, text) in [("app.ts", new), ("change.diff", &diff)] {
        std::fs::write(root.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.0.clone(),
            diff_file: Some(root.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let mut lines: Vec<usize> = output
        .findings
        .iter()
        .map(|finding| match finding.base_line {
            Some(_) => 0,
            None => finding.probe.location.line,
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines)
}

const OLD: &str = "\
import { join } from 'path'

export function label(name: string, sizes: Record<string, number>, limit = 5) {
  if (!(name in sizes)) return null
  let size = sizes[name]
  if (size > limit) {
    return 'large ' + name
  } else {
    return Math.max(size, name.length, 1)
  }
}

export class Store {
  path = ''
  open(path: string) {
    this.path = join('base', path)
    return [path].map(part => { return { part: part } })
  }
}
";

const NEW: &str = "\
import { join } from \"path\";

export function label(name: string, sizes: Record<string, number>, limit = 5) {
  if (!(name in sizes)) {
    return null;
  }
  const size = sizes[name];
  if (size > limit) {
    return \"large \" + name;
  }
  return Math.max(
    size,
    name.length,
    1,
  );
}

export class Store {
  path = \"\";
  open(path: string) {
    this.path = join(\"base\", path);
    return [path].map((part) => ({ part }));
  }
}
";

#[test]
fn a_file_only_a_formatter_rewrote_gives_no_finding() -> Result<(), String> {
    assert_eq!(lines_with_a_finding("on", OLD, NEW)?, Vec::<usize>::new());
    assert_eq!(lines_with_a_finding("off", NEW, OLD)?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_change_of_meaning_beside_a_rewrite_keeps_its_finding() -> Result<(), String> {
    for (at, from, to, line) in [
        ("limit", "size > limit", "size >= limit", 8),
        ("text", "\"large \"", "\"Large \"", 8),
        ("argument", "    1,\n", "    2,\n", 11),
        ("negated", "!(name in sizes)", "name in sizes", 4),
        ("mapped", "({ part })", "({ part: 1 })", 22),
    ] {
        let new = NEW.replace(from, to);
        assert_ne!(new, NEW, "{at}");
        let mut lines = lines_with_a_finding(at, OLD, &new)?;
        lines.retain(|line| *line > 0);
        assert!(
            !lines.is_empty() && lines.iter().all(|found| (line..line + 5).contains(found)),
            "{at}: {lines:?}"
        );
    }
    Ok(())
}

/// The finding about a statement without a partner sits on a rewritten line
/// that looks like it, so that finding stays.
#[test]
fn a_real_change_whose_finding_sits_on_a_rewritten_line_stays() -> Result<(), String> {
    for (at, old, new) in [
        (
            "removed",
            "export function save(out, x) {\n  out.push(x.id);\n  out.push(x.name);\n  return out;\n}\n",
            "export function save(out, x) {\n  out.push(\n    x.name,\n  );\n  return out;\n}\n",
        ),
        (
            "repeated",
            "export function save(out, x) {\n  out.push(x);\n  return out;\n}\n",
            "export function save(out, x) {\n  out.push((x));\n  out.push(x);\n  return out;\n}\n",
        ),
    ] {
        assert!(!lines_with_a_finding(at, old, new)?.is_empty(), "{at}");
    }
    // The control: without the removed call the wrapped one says nothing.
    let (old, new) = (
        "export function save(out, x) {\n  out.push(x.name);\n  return out;\n}\n",
        "export function save(out, x) {\n  out.push(\n    x.name,\n  );\n  return out;\n}\n",
    );
    assert_eq!(
        lines_with_a_finding("control", old, new)?,
        Vec::<usize>::new()
    );
    Ok(())
}
