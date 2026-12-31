//! RIPR-SPEC-0243 rule 31 / #21732: an awaited `waitFor` rejects when its
//! callback never passes, so the callback's unconditional assertions are the
//! test's own. A `waitFor` nobody awaits, a check an early attempt satisfies
//! and anything a condition guards keep the reading they had.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const TESTING_LIBRARY: &str =
    "import { waitFor } from '@testing-library/react';\nimport { expect, test, vi } from 'vitest';";
const VITEST: &str = "import { expect, test, vi } from 'vitest';";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The one finding for `run`, which passes `1` to its callback on the base
/// and `2` after the change, under one test holding `body`.
fn finding(header: &str, body: &str) -> Result<Value, String> {
    finding_for(
        "export function run(cb: (n: number) => void) {\n",
        ["  cb(1);", "  cb(2);"],
        "}\n",
        header,
        &format!("  const cb = vi.fn();\n  run(cb);\n{body}"),
    )
}

/// The one finding for `src/run.ts`, whose line 2 changes from the first to
/// the second of `lines` between `head` and `tail`, under one test holding
/// `body`.
fn finding_for(
    head: &str,
    [old, new]: [&str; 2],
    tail: &str,
    header: &str,
    body: &str,
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-wait-for-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*","@testing-library/react":"*"}}"#,
    )?;
    write_file(root, "src/run.ts", &format!("{head}{new}\n{tail}"))?;
    write_file(
        root,
        "src/custom.ts",
        "export async function waitFor(callback: () => unknown) {\n  void callback;\n}\n",
    )?;
    write_file(
        root,
        "test/run.test.ts",
        &format!(
            "{header}\nimport {{ run }} from '../src/run';\n\ntest('run', async () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/run.ts b/src/run.ts\n--- a/src/run.ts\n+++ b/src/run.ts\n@@ -1,2 +1,2 @@\n {head}-{old}\n+{new}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed call is line 2 of `run`, and the one
    // test is related to it.
    assert_eq!(finding["probe"]["file"], "src/run.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    assert_eq!(finding["related_tests"][0]["name"], "run", "{finding}");
    Ok(finding.clone())
}

fn class(header: &str, body: &str) -> Result<String, String> {
    let finding = finding(header, body)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

/// The class the test has with no assertion at all.
fn unasserted() -> Result<String, String> {
    class(TESTING_LIBRARY, "")
}

#[test]
fn an_awaited_wait_for_supplies_its_callbacks_assertions() -> Result<(), String> {
    let direct = class(TESTING_LIBRARY, "  expect(cb).toHaveBeenCalledWith(1);")?;
    assert_eq!(direct, "exposed", "the direct spelling is the reference");
    for (header, body) in [
        (
            TESTING_LIBRARY,
            "  await waitFor(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
        (
            TESTING_LIBRARY,
            "  await waitFor(() => expect(cb).toHaveBeenCalledWith(1));",
        ),
        (
            TESTING_LIBRARY,
            "  await waitFor(function () {\n    expect(cb).toHaveBeenCalledWith(1);\n  }, { timeout: 500 });",
        ),
        (
            TESTING_LIBRARY,
            "  await waitFor(async () => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
        (
            TESTING_LIBRARY,
            "  return waitFor(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
        (
            TESTING_LIBRARY,
            "  await waitFor(() => {\n    const expected = 1;\n    expect(expected).toBe(1);\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
        (
            "import { waitFor as eventually } from '@testing-library/dom';\nimport { expect, test, vi } from 'vitest';",
            "  await eventually(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
        (
            VITEST,
            "  await vi.waitFor(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        ),
    ] {
        assert_eq!(class(header, body)?, direct, "{header}\n{body}");
    }
    Ok(())
}

/// The assertion must still observe the change: another callback's payload
/// inside `waitFor` is no more a discriminator than it is outside.
#[test]
fn an_unrelated_assertion_inside_wait_for_is_not_credited() -> Result<(), String> {
    let body = "  const other = vi.fn();\n  other(1);\n  await waitFor(() => {\n    expect(other).toHaveBeenCalledWith(1);\n  });";
    assert_ne!(class(TESTING_LIBRARY, body)?, "exposed", "{body}");
    Ok(())
}

#[test]
fn a_wait_for_the_test_does_not_await_supplies_nothing() -> Result<(), String> {
    let unasserted = unasserted()?;
    assert_ne!(unasserted, "exposed");
    for body in [
        "  waitFor(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });",
        "  void waitFor(() => expect(cb).toHaveBeenCalledWith(1));",
        "  const pending = waitFor(() => expect(cb).toHaveBeenCalledWith(1));",
        "  await waitFor(() => expect(cb).toHaveBeenCalledWith(1)).catch(() => undefined);",
        "  try {\n    await waitFor(() => expect(cb).toHaveBeenCalledWith(1));\n  } catch {}",
    ] {
        assert_ne!(class(TESTING_LIBRARY, body)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn an_assertion_the_callback_may_skip_is_not_read() -> Result<(), String> {
    for callback in [
        "() => {\n    if (cb.mock.calls.length > 5) {\n      expect(cb).toHaveBeenCalledWith(1);\n    }\n  }",
        "() => {\n    if (cb.mock.calls.length > 0) return;\n    expect(cb).toHaveBeenCalledWith(1);\n  }",
        "() => {\n    return;\n    expect(cb).toHaveBeenCalledWith(1);\n  }",
        "() => {\n    try {\n      expect(cb).toHaveBeenCalledWith(1);\n    } catch {}\n  }",
        "() => {\n    [].forEach(() => expect(cb).toHaveBeenCalledWith(1));\n  }",
        "function* () {\n    expect(cb).toHaveBeenCalledWith(1);\n  }",
        "() => {\n    expect(Promise.resolve(cb)).resolves.toHaveBeenCalledWith(1);\n  }",
        "() => () => expect(cb).toHaveBeenCalledWith(1)",
    ] {
        let body = format!("  await waitFor({callback});");
        assert_ne!(class(TESTING_LIBRARY, &body)?, "exposed", "{body}");
    }
    Ok(())
}

/// The first attempt can pass before the change shows, so these say less
/// than the same check after the code has settled.
#[test]
fn a_check_an_early_attempt_satisfies_is_not_collected() -> Result<(), String> {
    for assertion in [
        "expect(cb).not.toHaveBeenCalledWith(2);",
        "expect(cb).not.toHaveBeenCalled();",
        "expect(cb).toHaveBeenCalledTimes(1);",
        "expect(cb).toHaveBeenLastCalledWith(1);",
    ] {
        let body = format!("  await waitFor(() => {{\n    {assertion}\n  }});");
        let finding = finding(TESTING_LIBRARY, &body)?;
        assert_ne!(finding["classification"], "exposed", "{body}");
        assert_eq!(
            finding["related_tests"][0]["oracle_kind"], "unknown",
            "no oracle is read from {assertion}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn only_the_librarys_own_wait_for_is_known_to_reject() -> Result<(), String> {
    let awaited = "  await waitFor(() => {\n    expect(cb).toHaveBeenCalledWith(1);\n  });";
    for header in [
        "import { waitFor } from '../src/custom';\nimport { expect, test, vi } from 'vitest';",
        "import { waitFor } from '@testing-library/react-hooks';\nimport { expect, test, vi } from 'vitest';",
        "async function waitFor(callback: () => unknown) { void callback; }\nimport { expect, test, vi } from 'vitest';",
        "export { waitFor } from '@testing-library/react';\nasync function waitFor(callback: () => unknown) { void callback; }\nimport { expect, test, vi } from 'vitest';",
    ] {
        assert_ne!(class(header, awaited)?, "exposed", "{header}");
    }
    let shadowed =
        format!("  const waitFor = async (callback: () => unknown) => void callback;\n{awaited}");
    assert_ne!(class(TESTING_LIBRARY, &shadowed)?, "exposed", "{shadowed}");
    let shadowed_vi = "  {\n    const vi = { waitFor: async (callback: () => unknown) => void callback };\n    await vi.waitFor(() => expect(cb).toHaveBeenCalledWith(1));\n  }";
    assert_ne!(class(VITEST, shadowed_vi)?, "exposed", "{shadowed_vi}");
    Ok(())
}

/// Each attempt computes `run(150)` anew, so its value is settled.
#[test]
fn a_fresh_call_of_the_changed_function_is_credited() -> Result<(), String> {
    for body in [
        "  await waitFor(() => expect(run(150)).toBe(130));",
        "  await waitFor(async () => {\n    expect(await run(150)).toBe(130);\n  });",
        "  await waitFor(async () => {\n    expect((await run(150)) as number).toBe(130);\n  });",
    ] {
        let finding = finding_for(
            "export function run(amount: number) {\n",
            ["  return amount - 20;", "  return amount - 10;"],
            "}\n",
            TESTING_LIBRARY,
            body,
        )?;
        assert_eq!(finding["classification"], "exposed", "{body}");
    }
    Ok(())
}

/// Found on refinedev/refine `useLogout`: the changed call's argument is
/// asserted nowhere, and a check of another member of a value the test
/// already holds is no witness of it.
#[test]
fn a_value_the_test_already_holds_is_not_collected() -> Result<(), String> {
    for (header, observed) in [
        (TESTING_LIBRARY, "view.data"),
        (TESTING_LIBRARY, "view.read().data"),
        (TESTING_LIBRARY, "`${view.data}`"),
        (VITEST, "view.data"),
    ] {
        let call = if header == VITEST {
            "vi.waitFor"
        } else {
            "waitFor"
        };
        let finding = finding_for(
            "export function run(close: (key: string) => void) {\n",
            ["  close('old');", "  close('new');"],
            "  const view = { data: 1, read: () => view };\n  return view;\n}\n",
            header,
            &format!(
                "  const view: any = run(() => undefined);\n  await {call}(() => {{\n    expect({observed}).toBe(1);\n  }});"
            ),
        )?;
        assert_ne!(
            finding["classification"], "exposed",
            "{observed}: {finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_kind"], "unknown",
            "{observed}: {finding}"
        );
    }
    Ok(())
}

/// A check that passes on both versions is no witness, inside a `waitFor` as
/// outside one: `2 * 2` and `2 + 2` are the same payload.
#[test]
fn an_input_that_hides_the_edit_is_not_credited() -> Result<(), String> {
    for (header, check) in [
        (VITEST, "expect(send).toHaveBeenCalledWith(PAY);"),
        (
            TESTING_LIBRARY,
            "await waitFor(() => { expect(send).toHaveBeenCalledWith(PAY); });",
        ),
        (
            TESTING_LIBRARY,
            "await waitFor(() => expect(send).toHaveBeenCalledWith(PAY));",
        ),
        (
            TESTING_LIBRARY,
            "await waitFor(() => {\n    expect(send).toHaveBeenCalledWith(PAY);\n  }, { timeout: 100 });",
        ),
        (
            TESTING_LIBRARY,
            "return waitFor(() => { expect(send).toHaveBeenCalledWith(PAY); });",
        ),
        (
            TESTING_LIBRARY,
            "await waitFor(() => { expect(send).toHaveBeenCalled(); expect(send).toHaveBeenCalledWith(PAY); });",
        ),
        (
            TESTING_LIBRARY,
            "await waitFor(() => { return expect(send).toHaveBeenCalledWith(PAY); });",
        ),
        (
            TESTING_LIBRARY,
            "await waitFor(async () => { await waitFor(() => { expect(send).toHaveBeenCalledWith(PAY); }); });",
        ),
        (
            VITEST,
            "await vi.waitFor(() => { expect(send).toHaveBeenCalledWith(PAY); });",
        ),
    ] {
        for (input, payload, expected) in [("2", "4", "weakly_exposed"), ("3", "5", "exposed")] {
            let found = finding_for(
                "export function run(q: number, send: (n: number) => void) {\n",
                ["  send(q * 2);", "  send(q + 2);"],
                "}\n",
                header,
                &format!(
                    "  const send = vi.fn();\n  run({input}, send);\n  {}\n",
                    check.replace("PAY", payload)
                ),
            )?;
            assert_eq!(
                found["classification"].as_str(),
                Some(expected),
                "{input}: {check}: {found}"
            );
        }
    }
    Ok(())
}
