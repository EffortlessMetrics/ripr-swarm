//! A changed argument of a mocked call, checked through what the mock returns
//! (#22525).
//!
//! `vi.spyOn(repo, "put").mockReturnValue(9)` answers `9` for any argument, so
//! `expect(new Users(repo).save(1)).toBe(9)` passes for `this.repo.put(n * 2)`
//! and for `this.repo.put(n * 3)`. Such a test earns no exact credit. A check of
//! the call itself, and a stand-in that uses its argument, keep theirs.
//! Every case runs `ripr check`, the production path. The outcomes were
//! confirmed with Vitest on both versions, apart from the cases that need
//! `sinon` or a missing helper file, which follow from their documented meaning.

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

const REPO: &str = "export class Repo {\n  put(n: any): any {\n    return n;\n  }\n}\n";
const RETURNS_CALL: &str = "return this.repo.put(n * 2);";
const CHECK: &str = "expect(new Users(repo).save(1)).toBe(9);";

/// `Users.save` with `body`, whose one-line edit moves `old` to `new`.
struct Owner {
    body: &'static str,
    more: &'static str,
    old: &'static str,
    new: &'static str,
}

const PUT: Owner = Owner {
    body: RETURNS_CALL,
    more: "",
    old: "n * 2",
    new: "n * 3",
};

/// The classes of the finding on the edited line for a Vitest file that holds
/// `tests` below its imports.
fn class_of(owner: &Owner, tests: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-mocked-argument-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let old_source = format!(
        "import {{ Repo }} from './repo';\nexport class Users {{\n  constructor(public repo: Repo) {{}}\n  save(n: number): any {{\n    {}\n  }}\n{}}}\n",
        owner.body, owner.more
    );
    let new_source = old_source.replacen(owner.old, owner.new, 1);
    let edited = old_source
        .lines()
        .zip(new_source.lines())
        .enumerate()
        .find(|(_, (before, after))| before != after);
    let Some((index, (before, after))) = edited else {
        return Err(format!("the edit of {} changes nothing", owner.old));
    };
    let line = index + 1;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(root, "src/repo.ts", REPO)?;
    write_file(root, "src/users.ts", &new_source)?;
    write_file(
        root,
        "test/users.test.ts",
        &format!(
            "import {{ afterEach, beforeEach, describe, expect, it, vi }} from 'vitest';\nimport {{ Users }} from '../src/users';\nimport {{ Repo }} from '../src/repo';\n{tests}"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/users.ts b/src/users.ts\n--- a/src/users.ts\n+++ b/src/users.ts\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{tests}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{tests}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{tests}: check output is not JSON ({error})"))?;
    // Fixture construction: one finding, on the edited line, related to the
    // test file.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("{tests}: expected one finding: {report}"));
    };
    let text = finding.to_string();
    if finding["probe"]["line"] != line || !text.contains("test/users.test.ts") {
        return Err(format!("{tests}: unexpected finding: {finding}"));
    }
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{tests}: no classification: {finding}"))?;
    if class == "weakly_exposed" {
        if !text.contains("does not depend on its arguments") {
            return Err(format!("{tests}: withheld for another reason: {finding}"));
        }
        let step = finding["recommended_next_step"]
            .as_str()
            .unwrap_or_default();
        if !step.contains("`toHaveBeenCalledWith`") {
            return Err(format!(
                "{tests}: the next step misses the argument: {step}"
            ));
        }
    }
    Ok(class.to_string())
}

fn test(body: &str) -> String {
    format!("it('saves', async () => {{\n  {body}\n}});\n")
}

fn assert_class(owner: &Owner, tests: &str, expected: &str) -> Result<(), String> {
    let class = class_of(owner, tests)?;
    if class == expected {
        return Ok(());
    }
    Err(format!("{tests}: read {class}, expected {expected}"))
}

#[test]
fn a_mock_that_ignores_its_arguments_hides_a_changed_argument() -> Result<(), String> {
    for setup in [
        "const repo = new Repo(); vi.spyOn(repo, 'put').mockReturnValue(9);",
        "const repo: any = { put: vi.fn(() => 9) };",
        "const repo: any = { put: vi.fn().mockReturnValue(9) };",
        "const repo: any = { put: () => 9 };",
        "const repo: any = { put: vi.fn((_n: number) => 9) };",
        "const repo = new Repo(); repo.put = vi.fn(() => 9);",
        "const repo = new Repo(); repo.put = vi.fn(); vi.mocked(repo.put).mockReturnValue(9);",
        "const repo: any = { put: vi.fn() }; (repo.put as any).mockReturnValue(9);",
        "const repo = new Repo(); const spy = vi.spyOn(repo, 'put'); spy.mockReturnValue(9);",
        "const put = vi.fn(() => 9); const repo: any = { put };",
    ] {
        assert_class(&PUT, &test(&format!("{setup} {CHECK}")), "weakly_exposed")?;
    }
    for tests in [
        test("expect(new Users({ put: () => 9 } as any).save(1)).toBe(9);"),
        test(
            "vi.spyOn(Repo.prototype, 'put').mockReturnValue(9); expect(new Users(new Repo()).save(1)).toBe(9);",
        ),
        test(
            "const users = new Users(new Repo()); vi.spyOn(users.repo, 'put').mockReturnValue(9); expect(users.save(1)).toBe(9);",
        ),
        format!(
            "let users: Users;\nbeforeEach(() => {{ const repo: any = {{ put: vi.fn().mockReturnValue(9) }}; users = new Users(repo); }});\n{}",
            test("expect(users.save(1)).toBe(9);")
        ),
    ] {
        assert_class(&PUT, &tests, "weakly_exposed")?;
    }
    Ok(())
}

#[test]
fn a_changed_field_of_the_argument_is_hidden_too() -> Result<(), String> {
    for body in [
        "return this.repo.put({ n, limit: 2 });",
        "return this.repo.put({\n      n,\n      limit: 2,\n    });",
    ] {
        let owner = Owner {
            body,
            more: "",
            old: "limit: 2",
            new: "limit: 3",
        };
        let tests = test(&format!(
            "const repo: any = {{ put: vi.fn(() => 9) }}; {CHECK}"
        ));
        assert_class(&owner, &tests, "weakly_exposed")?;
    }
    Ok(())
}

#[test]
fn a_check_of_the_argument_keeps_its_credit() -> Result<(), String> {
    for check in [
        "expect(repo.put).toHaveBeenCalledWith(3);",
        "expect(repo.put.mock.calls[0][0]).toBe(3);",
    ] {
        let tests = test(&format!(
            "const repo: any = {{ put: vi.fn(() => 9) }}; {CHECK} {check}"
        ));
        assert_class(&PUT, &tests, "exposed")?;
    }
    Ok(())
}

#[test]
fn other_ways_to_see_the_argument_keep_the_credit() -> Result<(), String> {
    let mocked = "const repo = new Repo(); const put = vi.spyOn(repo, 'put').mockReturnValue(9);";
    for check in [
        // The helper may look at the calls.
        "sent(put, 3);",
        "await sent(repo, 3);",
        "expect(put).toMatchSnapshot();",
        "expect(repo.put).toMatchInlineSnapshot(`[MockFunction put]`);",
    ] {
        let tests = format!(
            "import {{ sent }} from './sent';\n{}",
            test(&format!("{mocked} {CHECK} {check}"))
        );
        assert_class(&PUT, &tests, "exposed")?;
    }
    for check in [
        "sinon.assert.calledWithExactly(put, 3);",
        "sinon.assert.calledOnceWithExactly(put, 3);",
        "expect(put.calledWithMatch(3)).toBe(true);",
    ] {
        let tests = format!(
            "import sinon from 'sinon';\n{}",
            test(&format!(
                "const repo = new Repo(); const put = sinon.stub(repo, 'put').returns(9); {CHECK} {check}"
            ))
        );
        assert_class(&PUT, &tests, "exposed")?;
    }
    Ok(())
}

#[test]
fn a_real_call_after_the_mocked_one_keeps_the_credit() -> Result<(), String> {
    let again = "expect(new Users(repo).save(1)).toBe(3);";
    for between in [
        "vi.spyOn(repo, 'put').mockReturnValueOnce(9);",
        "if (new Date(0).getTime() === 1) vi.spyOn(repo, 'put').mockReturnValue(9);",
    ] {
        let tests = test(&format!(
            "const repo = new Repo(); {between} {CHECK} {again}"
        ));
        assert_class(&PUT, &tests, "exposed")?;
    }
    for restore in ["vi.restoreAllMocks();", "sinon.restore();"] {
        let tests = test(&format!(
            "const repo = new Repo(); vi.spyOn(repo, 'put').mockReturnValue(9); {CHECK} {restore} {again}"
        ));
        assert_class(&PUT, &tests, "exposed")?;
    }
    // A hook restores after the check, and one answer is enough for one call.
    for tests in [
        format!(
            "afterEach(() => {{ vi.restoreAllMocks(); }});\n{}",
            test(&format!(
                "const repo = new Repo(); vi.spyOn(repo, 'put').mockReturnValue(9); {CHECK}"
            ))
        ),
        test(&format!(
            "const repo = new Repo(); vi.spyOn(repo, 'put').mockReturnValueOnce(9); {CHECK}"
        )),
    ] {
        assert_class(&PUT, &tests, "weakly_exposed")?;
    }
    Ok(())
}

#[test]
fn a_stand_in_that_uses_its_argument_keeps_the_credit() -> Result<(), String> {
    for setup in [
        "const repo = new Repo();",
        "const repo = new Repo(); vi.spyOn(repo, 'put');",
        "const repo = new Repo(); vi.spyOn(repo, 'put').mockReturnValue(9).mockRestore();",
        "const repo: any = { put: vi.fn((n: number) => n) };",
        "const repo: any = { put: (n: number) => n };",
        "const repo: any = { put(n: number) { return n; } };",
        "const repo: any = { put: vi.fn(function () { return arguments[0]; }) };",
        "const repo: any = { put: vi.fn(() => 9) }; repo.put.mockImplementation((n: number) => n);",
        // The mock belongs to an object the owner never gets.
        "const other: any = { put: vi.fn(() => 9) }; other.put(); const repo = new Repo();",
    ] {
        let tests = test(&format!("{setup} expect(new Users(repo).save(1)).toBe(3);"));
        assert_class(&PUT, &tests, "exposed")?;
    }
    // One test mocks the call, the next one runs it.
    let tests = format!(
        "it('mocked', () => {{\n  const repo: any = {{ put: vi.fn(() => 9) }}; {CHECK}\n}});\n{}",
        test("expect(new Users(new Repo()).save(1)).toBe(3);")
    );
    assert_class(&PUT, &tests, "exposed")
}

#[test]
fn an_edit_that_does_more_than_give_an_argument_keeps_the_credit() -> Result<(), String> {
    let mocked = "const repo: any = { put: vi.fn(() => 9) };";
    for (owner, expected) in [
        (
            Owner {
                body: "return this.repo.put(n) + 2;",
                more: "",
                old: "+ 2",
                new: "+ 3",
            },
            "12",
        ),
        (
            Owner {
                body: "let sent = 0; this.repo.put((sent = n * 2)); return sent;",
                more: "",
                old: "n * 2",
                new: "n * 3",
            },
            "3",
        ),
        (
            Owner {
                body: "return this.names.put(n * 2);",
                more: "  names = { put: (n: number) => n };\n",
                old: "n * 2",
                new: "n * 3",
            },
            "3",
        ),
    ] {
        let tests = test(&format!(
            "{mocked} expect(new Users(repo).save(1)).toBe({expected});"
        ));
        assert_class(&owner, &tests, "exposed")?;
    }
    Ok(())
}
