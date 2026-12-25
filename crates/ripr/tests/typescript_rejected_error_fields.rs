//! A rejected error matched on a field the edit does not move (#20319).
//!
//! `await expect(load(-1)).rejects.toMatchObject({ code: "E_BAD" })` compares
//! only `code`. An edit of the thrown error's message leaves it alone, so the
//! assertion passes on both versions. A matched object that lists the changed
//! field keeps its credit. Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One edit of `src/m.ts`: `@@` in `source` stands for `old`, then `new`.
struct Edit {
    source: &'static str,
    old: &'static str,
    new: &'static str,
}

/// The class of the one finding on the edited line when `src/m.test.ts` is
/// `test`.
fn class_of(edit: &Edit, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-rejected-error-fields-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let line = edit
        .source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = edit.source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &edit.source.replace("@@", edit.new))?;
    write_file(root, "src/m.test.ts", test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", edit.old),
            text.replace("@@", edit.new),
            at = line + 1,
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    // Fixture construction: one finding, on the edited line, related to the
    // test file.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 || !finding.to_string().contains("src/m.test.ts") {
        return Err(format!("unexpected finding: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// Every named case reads `expected`.
fn assert_class(cases: &[(&str, &Edit, String)], expected: &str) -> Result<(), String> {
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(name, edit, test)| match class_of(edit, test) {
            Ok(class) if class == expected => None,
            Ok(class) => Some(format!("{name}: expected {expected}, got {class}")),
            Err(error) => Some(format!("{name}: {error}")),
        })
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// The message of an error class of the same file.
const MESSAGE: Edit = Edit {
    source: r#"export class HttpError extends Error {
  code = "E_BAD";
  constructor(message: string, public status: number) {
    super(message);
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw @@;
  }
  return id;
}
"#,
    old: r#"new HttpError("bad id " + id, 400)"#,
    new: r#"new HttpError("wrong id " + id, 400)"#,
};

/// Another constructor argument of the same class.
const STATUS: Edit = Edit {
    source: r#"export class HttpError extends Error {
  code = "E_BAD";
  constructor(message: string, public status: number) {
    super(message);
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw @@;
  }
  return id;
}
"#,
    old: r#"new HttpError("bad id " + id, 400)"#,
    new: r#"new HttpError("bad id " + id, 401)"#,
};

/// The message of a built-in `Error`.
const PLAIN: Edit = Edit {
    source: r#"export class HttpError extends Error {
  code = "E_BAD";
  constructor(message: string, public status: number) {
    super(message);
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw @@;
  }
  return id;
}
"#,
    old: r#"new Error("bad id " + id)"#,
    new: r#"new Error("wrong id " + id)"#,
};

/// A class that copies an argument into `code`.
const DERIVED: Edit = Edit {
    source: r#"export class HttpError extends Error {
  code: number;
  constructor(message: string, status: number) {
    super(message);
    this.code = status;
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw @@;
  }
  return id;
}
"#,
    old: r#"new HttpError("bad id " + id, 400)"#,
    new: r#"new HttpError("wrong id " + id, 400)"#,
};

/// A Vitest file that imports the owner.
fn file(rest: &str) -> String {
    format!("import {{ expect, it }} from \"vitest\";\nimport {{ load }} from \"./m\";\n{rest}")
}

/// #20319: none of the listed fields can change.
#[test]
fn a_match_that_lists_no_moved_field_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "code, message edited",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "E_BAD" });
});
"#,
                ),
            ),
            (
                "code, status edited",
                &STATUS,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "E_BAD" });
});
"#,
                ),
            ),
            (
                "name, message edited",
                &PLAIN,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ name: "Error" });
});
"#,
                ),
            ),
            (
                "an empty object",
                &PLAIN,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({});
});
"#,
                ),
            ),
            (
                "status, message edited",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ status: 400 });
});
"#,
                ),
            ),
            (
                "message, status edited",
                &STATUS,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ message: "bad id -1" });
});
"#,
                ),
            ),
            (
                "a copied argument, message edited",
                &DERIVED,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: 400 });
});
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// The listed field is the one the edit moves.
#[test]
fn a_match_that_lists_the_moved_field_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "message",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ message: "bad id -1" });
});
"#,
                ),
            ),
            (
                "message of a built-in error",
                &PLAIN,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ message: "bad id -1" });
});
"#,
                ),
            ),
            (
                "status",
                &STATUS,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ status: 400 });
});
"#,
                ),
            ),
            (
                "code and message",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "E_BAD", message: "bad id -1" });
});
"#,
                ),
            ),
        ],
        "exposed",
    )
}
