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

/// The owner's file with the edited throw inside `body`.
fn wrapped(body: &'static str) -> Edit {
    Edit {
        source: body,
        old: r#"new Error("OLD")"#,
        new: r#"new Error("NEW")"#,
    }
}

const REJECTS_CODE: &str = r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ code: "NEW" });
});
"#;

/// The test sees the error a handler builds from the thrown one, so the
/// listed field can hold the edited message.
#[test]
fn an_error_the_owner_catches_again_keeps_its_credit() -> Result<(), String> {
    let caught = wrapped(
        r#"export async function load(n: number): Promise<number> {
  try {
    if (n < 0) {
      throw @@;
    }
  } catch (e) {
    throw Object.assign(new Error("x"), { code: (e as Error).message });
  }
  return n;
}
"#,
    );
    let chained = wrapped(
        r#"export function load(n: number): Promise<number> {
  return Promise.resolve(n).then((v) => {
    if (v < 0) {
      throw @@;
    }
    return v;
  }).catch((e) => Promise.reject({ code: (e as Error).message }));
}
"#,
    );
    let inner = wrapped(
        r#"export async function load(n: number): Promise<number> {
  const check = (v: number) => {
    if (v < 0) {
      throw @@;
    }
  };
  try {
    check(n);
  } catch (e) {
    throw Object.assign(new Error("x"), { code: (e as Error).message });
  }
  return n;
}
"#,
    );
    assert_class(
        &[
            ("try", &caught, file(REJECTS_CODE)),
            ("promise chain", &chained, file(REJECTS_CODE)),
            ("local function", &inner, file(REJECTS_CODE)),
        ],
        "exposed",
    )
}

/// Controls: a handler that cannot see the thrown error changes nothing.
#[test]
fn a_handler_away_from_the_throw_earns_no_exact_credit() -> Result<(), String> {
    let in_catch = wrapped(
        r#"export async function load(n: number): Promise<number> {
  try {
    return JSON.parse(String(n));
  } catch {
    throw @@;
  }
}
"#,
    );
    let earlier = wrapped(
        r#"export async function load(n: number): Promise<number> {
  try {
    n = Math.abs(n) - 9;
  } catch {
    n = 0;
  }
  if (n < 0) {
    throw @@;
  }
  return n;
}
"#,
    );
    let callback = wrapped(
        r#"export function load(n: number): Promise<number> {
  return Promise.resolve(n).then((v) => {
    if (v < 0) {
      throw @@;
    }
    return v;
  });
}
"#,
    );
    assert_class(
        &[
            ("catch block", &in_catch, file(REJECTS_CODE)),
            ("earlier try", &earlier, file(REJECTS_CODE)),
            ("then callback", &callback, file(REJECTS_CODE)),
            (
                "a local bound to the call",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  const pending = load(-1);
  await expect(pending).rejects.toMatchObject({ code: "E_BAD" });
});
"#,
                ),
            ),
            (
                "an arrow",
                &MESSAGE,
                file(
                    r#"it("c", async () => {
  await expect(() => load(-1)).rejects.toMatchObject({ code: "E_BAD" });
});
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Another function stands between the changed throw and the test, so the
/// matched object is no gap in the test.
#[test]
fn a_throw_reached_through_another_function_keeps_its_reading() -> Result<(), String> {
    let helper = wrapped(
        r#"function check(n: number): number {
  if (n < 0) {
    throw @@;
  }
  return n;
}
export function load(n: number): Promise<number> {
  return Promise.resolve(n)
    .then(check)
    .catch((e) => Promise.reject({ code: (e as Error).message }));
}
"#,
    );
    let class = class_of(&helper, &file(REJECTS_CODE))?;
    if class == "weakly_exposed" {
        return Err(format!("a gap that is not there: {class}"));
    }
    Ok(())
}

/// A comment beside the listed key does not hide it.
#[test]
fn a_comment_after_the_moved_field_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[(
            "block comment",
            &MESSAGE,
            file(
                r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ message /* text */: "wrong id -1" });
});
"#,
            ),
        )],
        "exposed",
    )
}

/// The owner's file around one edited throw for a missing user.
fn guarded(old: &'static str, new: &'static str) -> Edit {
    Edit {
        source: r#"export class HttpError extends Error {
  code = "E_BAD";
  constructor(message: string, public detail?: unknown) {
    super(message);
  }
}
export async function load(user: any): Promise<number> {
  if (!user || !user.ok) {
    throw @@;
  }
  return 1;
}
"#,
        old,
        new,
    }
}

const REJECTS_NULL: &str = r#"it("c", async () => {
  await expect(load(null)).rejects.toMatchObject({ code: "E_BAD" });
});
"#;

/// #22004: without its guard the read of a missing user throws a `TypeError`,
/// which has no `code`.
#[test]
fn a_message_that_loses_its_null_guard_keeps_its_credit() -> Result<(), String> {
    let choice = guarded(
        r#"new HttpError("no " + (user ? user.name : "?"))"#,
        r#"new HttpError("no " + user.name)"#,
    );
    let and = guarded(
        r#"new HttpError("no " + (user && user.name))"#,
        r#"new HttpError("no " + user.name)"#,
    );
    let other_guard = guarded(
        r#"new HttpError("no " + (user ? user.name : "?"))"#,
        r#"new HttpError("no " + (user === null ? user.name : "?"))"#,
    );
    assert_class(
        &[
            ("conditional", &choice, file(REJECTS_NULL)),
            ("logical", &and, file(REJECTS_NULL)),
            ("another guard", &other_guard, file(REJECTS_NULL)),
        ],
        "exposed",
    )
}

/// Controls: the read is as safe as it was.
#[test]
fn a_message_that_keeps_its_null_guard_earns_no_exact_credit() -> Result<(), String> {
    let choice = guarded(
        r#"new HttpError("no " + (user ? user.name : "?"))"#,
        r#"new HttpError("none " + (user ? user.name : "?"))"#,
    );
    let chain = guarded(
        r#"new HttpError("no " + user?.name)"#,
        r#"new HttpError("none " + user?.name)"#,
    );
    let fallback = guarded(
        r#"new HttpError(user ? user.name : "none")"#,
        r#"new HttpError(user ? user.name : "nobody")"#,
    );
    let beside = guarded(
        r#"new HttpError(`no ${user && user.name + "!"}`)"#,
        r#"new HttpError(`no ${user && user.name + "?"}`)"#,
    );
    assert_class(
        &[
            ("conditional", &choice, file(REJECTS_NULL)),
            ("optional chain", &chain, file(REJECTS_NULL)),
            ("the other arm", &fallback, file(REJECTS_NULL)),
            ("text beside the read", &beside, file(REJECTS_NULL)),
        ],
        "weakly_exposed",
    )
}

/// Controls: the guard is written another way or says more, so the read is
/// still safe.
#[test]
fn a_message_that_rewrites_its_null_guard_earns_no_exact_credit() -> Result<(), String> {
    let edits: Vec<Edit> = [
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user && user.ok === false ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(!user ? "?" : user.name)"#,
        ),
        (
            r#"new HttpError(user != null ? user.name : "?")"#,
            r#"new HttpError(user ? user.name : "none")"#,
        ),
        (
            r#"new HttpError(user && user.tag && user.name)"#,
            r#"new HttpError(user && (user.tag && user.name) + "!")"#,
        ),
        (
            r#"new HttpError(user && user.n > 1 ? user.name : "one")"#,
            r#"new HttpError(user && 2 < user.n ? user.name : "single")"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user?.ok ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user?.n > 1 ? user.name : "?")"#,
            r#"new HttpError(user?.n > 5 ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(!user || !user.ok ? "?" : user.name)"#,
            r#"new HttpError(user && user.ok ? user.name : "none")"#,
        ),
        // Without the guard on `ok` the read is as safe.
        (
            r#"new HttpError(user && user.ok ? user.name : "?")"#,
            r#"new HttpError(user ? user.name : "?")"#,
        ),
        // The old argument read the member inside an `await` or a `new`.
        (
            r#"new HttpError("no " + (await user.name))"#,
            r#"new HttpError("no " + user.name)"#,
        ),
        (
            r#"new HttpError("no " + new Set(user.tags).size)"#,
            r#"new HttpError("no " + user.tags)"#,
        ),
    ]
    .into_iter()
    .map(|(old, new)| guarded(old, new))
    .collect();
    let cases: Vec<_> = edits
        .iter()
        .map(|edit| (edit.new, edit, file(REJECTS_NULL)))
        .collect();
    assert_class(&cases, "weakly_exposed")
}

/// Controls: the old argument never asked whether the value it reads is there.
#[test]
fn a_message_that_drops_a_guard_about_something_else_earns_no_exact_credit() -> Result<(), String> {
    let edits: Vec<Edit> = [
        // The old argument always reads `user.nick`, so `user` is there.
        (
            r#"new HttpError(user.nick || user.name)"#,
            r#"new HttpError(user.name || user.nick)"#,
        ),
        (
            r#"new HttpError(user.nick ? user.nick + user.name : "?")"#,
            r#"new HttpError("by " + user.name + user.tag)"#,
        ),
        (
            r#"new HttpError(user instanceof TypeError ? user.name : String(user))"#,
            r#"new HttpError(user instanceof Error ? user.name : String(user))"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user instanceof Error ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(typeof user === "string" ? user : user.name)"#,
            r#"new HttpError(user instanceof Error ? user.name : String(user))"#,
        ),
        (
            r#"new HttpError(LEVEL < 5 ? LIMITS.low : LIMITS.high)"#,
            r#"new HttpError(LEVEL < 5 ? LIMITS.high : LIMITS.low)"#,
        ),
        (
            r#"new HttpError(DEBUG ? "bad " + user.name : "bad")"#,
            r#"new HttpError("bad " + user.name)"#,
        ),
        (
            r#"new HttpError("bad")"#,
            r#"new HttpError("bad " + this.name)"#,
        ),
        (
            r#"new HttpError(user !== null ? user.name : "?")"#,
            r#"new HttpError(user ? user.name : "none")"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user && "name" in user ? user.name : "?")"#,
        ),
        (
            r#"new HttpError("?")"#,
            r#"new HttpError(typeof user === "object" && user !== null && "name" in user ? user.name : "?")"#,
        ),
        (
            r#"new HttpError("?")"#,
            r#"new HttpError(user instanceof Error && "code" in user ? user.name : "?")"#,
        ),
        // The new guard still asks for `user`.
        (
            r#"new HttpError(user?.role === "admin" ? user.name : "?")"#,
            r#"new HttpError(user?.role === ADMIN ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user?.ok ? user.name : "?")"#,
            r#"new HttpError((user?.ok ?? false) ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user?.n > 0 ? user.name : "?")"#,
            r#"new HttpError((user?.n ?? 0) > 0 ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user?.role === "admin" ? user.name : "?")"#,
            r#"new HttpError(user?.role === `admin` ? user.name : "?")"#,
        ),
        // One of the two had to be there before the edit, too.
        (
            r#"new HttpError(user ? user.name : TEAM.name)"#,
            r#"new HttpError(TEAM ? TEAM.name : user.name)"#,
        ),
        (
            r#"new HttpError(user && user.name || TEAM.name)"#,
            r#"new HttpError(TEAM && TEAM.name || user.name)"#,
        ),
        // The value was read under a longer name before.
        (
            r#"new HttpError("no " + REQUEST.user.id)"#,
            r#"new HttpError("no " + user.id)"#,
        ),
        // Another argument always reads `user`.
        (
            r#"new HttpError(user ? user.name : "?", user.id)"#,
            r#"new HttpError(user.name, user.id)"#,
        ),
        // Many alternatives before the same guard.
        (
            r#"new HttpError(K === 1 && M === 1 ? "a" : K === 2 && M === 2 ? "b" : K === 3 && M === 3 ? "c" : K === 4 && M === 4 ? "d" : K === 5 && M === 5 ? "e" : user && "no " + user.name)"#,
            r#"new HttpError(K === 1 && M === 1 ? "a" : K === 2 && M === 2 ? "b" : K === 3 && M === 3 ? "c" : K === 4 && M === 4 ? "d" : K === 5 && M === 5 ? "e" : user && "none " + user.name)"#,
        ),
    ]
    .into_iter()
    .map(|(old, new)| guarded(old, new))
    .collect();
    let cases: Vec<_> = edits
        .iter()
        .map(|edit| (edit.new, edit, file(REJECTS_NULL)))
        .collect();
    assert_class(&cases, "weakly_exposed")
}

/// Weaker guards let the read of a missing user through.
#[test]
fn a_message_that_weakens_its_null_guard_keeps_its_credit() -> Result<(), String> {
    let edits: Vec<Edit> = [
        (
            r#"new HttpError(user && user.name)"#,
            r#"new HttpError(user || user.name)"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user || !user ? user.name : "?")"#,
        ),
        (
            r#"new HttpError(user ? user.name : "?")"#,
            r#"new HttpError(user ? "?" : user.name)"#,
        ),
        (
            r#"new HttpError(user != null ? user.name : "?")"#,
            r#"new HttpError(user == null ? user.name : "?")"#,
        ),
        // `in` throws by itself for a missing value or a text.
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError("name" in user ? "no " + user.name : "no user")"#,
        ),
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError(user && "name" in user ? "no " + user.name : "no user")"#,
        ),
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError(typeof user === "object" && "name" in user ? "no " + user.name : "no user")"#,
        ),
        (
            r#"new HttpError("no " + LIMITS.low)"#,
            r#"new HttpError("no " + ("code" in user ? LIMITS.low + LIMITS.high : LIMITS.low))"#,
        ),
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError(user !== null && (user?.age ?? 0) < 18 ? user.name : "no user")"#,
        ),
        // `null !== undefined` holds, and so does `undefined !== null`.
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError(user !== undefined ? "no " + user.name : "no user")"#,
        ),
        (
            r#"new HttpError("no user")"#,
            r#"new HttpError(user?.name !== null ? "no " + user.name : "no user")"#,
        ),
        (
            r#"new HttpError(user !== null ? user.name : "?")"#,
            r#"new HttpError(user !== undefined ? user.name : "?")"#,
        ),
        (
            r#"new HttpError("no " + user?.address.city)"#,
            r#"new HttpError("no " + user.address.city)"#,
        ),
    ]
    .into_iter()
    .map(|(old, new)| guarded(old, new))
    .collect();
    let cases: Vec<_> = edits
        .iter()
        .map(|edit| (edit.new, edit, file(REJECTS_NULL)))
        .collect();
    assert_class(&cases, "exposed")
}

/// #22004: an imported class can store its first argument anywhere, also when
/// it is named like a built-in error.
#[test]
fn an_imported_class_named_like_a_built_in_error_keeps_its_credit() -> Result<(), String> {
    let edit = Edit {
        source: r#"import { SyntaxError } from "./errors";
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@;
  }
  return n;
}
"#,
        old: r#"new SyntaxError("bad", 1)"#,
        new: r#"new SyntaxError("bad", 2)"#,
    };
    let message = Edit {
        source: edit.source,
        old: r#"new SyntaxError("bad")"#,
        new: r#"new SyntaxError("worse")"#,
    };
    let test = file(
        r#"it("c", async () => {
  await expect(load(-1)).rejects.toMatchObject({ line: 1 });
});
"#,
    );
    assert_class(
        &[
            ("second argument", &edit, test.clone()),
            ("first argument", &message, test),
        ],
        "exposed",
    )
}

/// Controls: the name means the built-in class where the error is thrown.
#[test]
fn a_built_in_error_named_elsewhere_earns_no_exact_credit() -> Result<(), String> {
    let elsewhere = wrapped(
        r#"import type { Error } from "./errors";
export function text<Error>(value: Error): Error {
  return value;
}
export function echo(Error: string): string {
  try {
    return Error;
  } catch (Error) {
    return "";
  }
}
let callback: ((Error: unknown) => void) | undefined;
export class Runner {
  static {
    const Error = 1;
    callback = () => void Error;
  }
  on!: (Error: unknown) => void;
}
export const Named = class Error {};
namespace Codes {
  export const Error = "E";
}
for (const Error of [1]) {
  callback?.(Error);
}
export async function load(n: number): Promise<number> {
  if (n < 0) {
    throw @@;
  }
  return n;
}
"#,
    );
    assert_class(
        &[("other scopes", &elsewhere, file(REJECTS_CODE))],
        "weakly_exposed",
    )
}

/// A `var` leaves its block, so the name means that class at the throw.
#[test]
fn a_class_bound_by_a_var_in_a_block_keeps_its_credit() -> Result<(), String> {
    let edit = Edit {
        source: r#"export class HttpError extends Error {
  code = "E_BAD";
}
export async function load(n: number): Promise<number> {
  {
    var HttpError: any = class extends Error {
      code: string;
      constructor(message: string) {
        super(message);
        this.code = message;
      }
    };
  }
  if (n < 0) {
    throw @@;
  }
  return n;
}
"#,
        old: r#"new HttpError("E_BAD")"#,
        new: r#"new HttpError("E_WORSE")"#,
    };
    assert_class(&[("var", &edit, file(REJECTS_CODE))], "exposed")
}

/// The test of the `if` around the throw shows whether `user` can be missing.
#[test]
fn the_test_around_the_throw_can_make_a_null_guard_needless() -> Result<(), String> {
    let under = |test: &str, old: &'static str, new: &'static str| Edit {
        source: String::leak(guarded(old, new).source.replace("!user || !user.ok", test)),
        old,
        new,
    };
    let (guard, bare) = (
        r#"new HttpError("no " + (user ? user.name : "?"))"#,
        r#"new HttpError("no " + user.name)"#,
    );
    let plain = r#"new HttpError("no user")"#;
    let (two, two_more) = (
        r#"new HttpError(user ? user.name : "?", this.low)"#,
        r#"new HttpError(user.name, this.high)"#,
    );
    let more = r#"new HttpError("no " + user.name + user?.id)"#;
    let needless = [
        under("!user.ok", guard, bare),
        under("user && !user.ok", guard, bare),
        under("user.ok === false", guard, bare),
        under("user instanceof Error", guard, bare),
        under("\"name\" in user", guard, bare),
        under("LEVEL > 4 && \"name\" in user", guard, bare),
        under("LEVEL > 4 && !(\"name\" in user)", guard, bare),
        under("LEVEL > 4 && !user.ok", guard, bare),
        under("LEVEL > 4 && user.ok === false", guard, bare),
        under("LEVEL > 4 && !allowed(user.id)", guard, bare),
        under("\"name\" in user?.data", guard, bare),
        under("\"ok\" in (user ?? {})", guard, bare),
        under(
            "LEVEL < 4 || user.ok) {\n    return 0;\n  } else if (true",
            guard,
            bare,
        ),
        under(
            "LEVEL < 4 || !(\"name\" in user)) {\n    return 0;\n  } else if (true",
            guard,
            bare,
        ),
        under(
            "!user) {\n    return 0;\n  } else if (!user.ok",
            guard,
            bare,
        ),
        under("!user) {\n    return 0;\n  } else if (true", guard, bare),
    ];
    let needed = [
        under("user == null || !user.ok", guard, bare),
        under("!user?.ok", guard, bare),
        under("LEVEL > 4 || \"name\" in user", guard, bare),
        under("LEVEL > 4 || user.ok", guard, bare),
        under("!(LEVEL > 4 && user.ok)", guard, bare),
        // A default says nothing about `user`, and the edit reads more.
        under("!(\"id\" in (user ?? {}))", guard, more),
        under("(user?.age ?? 0) < 18", guard, more),
        under("(user?.age ?? 0) < 18", two, two_more),
        under("!user", plain, bare),
        under("user) {\n    return 0;\n  } else if (true", guard, bare),
        // The value the test read is gone at the throw.
        Edit {
            source: r#"export class HttpError extends Error {
  code = "E_BAD";
}
export async function load(user: any): Promise<number> {
  if (user === null || user.ok === false) {
    user = null;
    throw @@;
  }
  return 1;
}
"#,
            old: plain,
            new: bare,
        },
        Edit {
            source: r#"export class HttpError extends Error {
  code = "E_BAD";
}
let session: any = { expired: true, id: 1 };
export async function load(user: any): Promise<number> {
  if (session.expired) {
    session = user;
    throw @@;
  }
  return 1;
}
"#,
            old: plain,
            new: r#"new HttpError("expired " + session.id)"#,
        },
    ];
    let test = file(
        r#"it("c", async () => {
  await expect(load({ ok: false })).rejects.toMatchObject({ code: "E_BAD" });
});
"#,
    );
    let cases: Vec<_> = needless
        .iter()
        .map(|edit| (edit.source, edit, test.clone()))
        .collect();
    assert_class(&cases, "weakly_exposed")?;
    let cases: Vec<_> = needed
        .iter()
        .map(|edit| (edit.source, edit, file(REJECTS_NULL)))
        .collect();
    assert_class(&cases, "exposed")
}
