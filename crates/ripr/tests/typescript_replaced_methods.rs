//! Replaced class methods and rebound receivers (#15950, #6980).
//!
//! A method the test file replaces (`c.apply = fake`, a `spyOn`/`stub` naming
//! it) or a receiver the body rebinds (`c = new Other()`) does not run the
//! changed method, so the test must not keep an owner-call relation. Every
//! case runs `ripr check`, the production path, and every withheld case has
//! a credited twin that differs only in the property under test.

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

/// The classification and related-test count of one finding.
struct OwnerFinding {
    class: String,
    related: usize,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-replaced-method-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    let related = finding["related_tests"].as_array().map_or(0, Vec::len);
    Ok(OwnerFinding { class, related })
}

const CART: &str = "export class Cart {\n  total = 0;\n  apply(amount: number, threshold: number): number {\n    if (amount >= threshold) {\n      return amount - 10;\n    }\n    return amount;\n  }\n  static make(amount: number, threshold: number): number {\n    if (amount >= threshold) {\n      return amount - 10;\n    }\n    return amount;\n  }\n}\n";
const OTHER: &str = "export class Other {\n  apply(amount: number, threshold: number): number {\n    return amount;\n  }\n}\n";
const HEADER: &str = "import { describe, it, expect, vi, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\nimport { Other } from '../src/other';\n";

#[derive(Clone, Copy)]
enum Owner {
    Apply,
    Make,
}

/// Whether the finding for `owner` keeps any related test, for a test file of
/// `HEADER`, `preamble` (file-level code) and one test with `body`.
fn related(label: &str, owner: Owner, preamble: &str, body: &str) -> Result<bool, String> {
    let test = format!(
        "{HEADER}{preamble}\ndescribe('cart', () => {{\n  it('keeps amount at threshold', () => {{\n{body}\n  }});\n}});\n"
    );
    let (line, name) = match owner {
        Owner::Apply => (4, "apply"),
        Owner::Make => (10, "make"),
    };
    let finding = owner_finding(
        label,
        &[
            ("src/cart.ts", CART),
            ("src/other.ts", OTHER),
            ("tests/cart.test.ts", &test),
        ],
        "src/cart.ts",
        (line, "    if (amount > threshold) {"),
        name,
    )?;
    // The relation and the class are read separately and must agree: a
    // withheld relation leaves no related test and no static path.
    let related = finding.related > 0;
    if related == (finding.class == "no_static_path") {
        return Err(format!(
            "{label}: {} related tests but class {}",
            finding.related, finding.class
        ));
    }
    Ok(related)
}

/// Checks every `(label, preamble, body)` case and reports each miss.
fn assert_all(owner: Owner, cases: &[(&str, &str, &str)], expected: bool) -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, preamble, body) in cases {
        let got = related(label, owner, preamble, body)?;
        if got != expected {
            misses.push(format!("{label}: expected related={expected}, got {got}"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const CALL: &str = "    expect(c.apply(100, 100)).toBe(90);";

#[test]
fn an_unreplaced_method_on_a_constructed_receiver_relates() -> Result<(), String> {
    // Controls: each twin of a withheld case below, with the replacement
    // removed, aimed at another member, or the receiver left alone.
    assert_all(
        Owner::Apply,
        &[
            (
                "m-control-bracket-other-member",
                "",
                &format!("    const c = new Cart();\n    c['total'] = 5;\n{CALL}"),
            ),
            (
                "m-control",
                "",
                &format!("    const c = new Cart();\n{CALL}"),
            ),
            (
                "m-control-let",
                "",
                &format!("    let c: any = new Cart();\n{CALL}"),
            ),
            (
                "m-control-other-member-assigned",
                "",
                &format!("    const c = new Cart();\n    c.total = 5;\n{CALL}"),
            ),
            (
                "m-control-other-member-spied",
                "",
                &format!(
                    "    const c = new Cart();\n    vi.spyOn(c, 'total', 'get').mockReturnValue(1);\n{CALL}"
                ),
            ),
            (
                "m-control-other-receiver-rebound",
                "",
                &format!(
                    "    let o: any = new Other();\n    o = new Other();\n    const c = new Cart();\n{CALL}"
                ),
            ),
            // A block-scoped redeclaration shadows the receiver; the first
            // binding still holds the instance the earlier call ran on.
            (
                "m-control-shadowed-in-block",
                "",
                &format!(
                    "    const c = new Cart();\n{CALL}\n    {{\n      const c = new Other();\n      c.apply(1, 2);\n    }}"
                ),
            ),
            (
                "m-control-inline",
                "",
                "    expect(new Cart().apply(100, 100)).toBe(90);",
            ),
            (
                "m-control-hook-receiver",
                "let c: Cart;\nbeforeEach(() => { c = new Cart(); });\n",
                CALL,
            ),
            (
                "m-control-mock-calls-read",
                "",
                &format!(
                    "    const log = vi.fn();\n    const c = new Cart();\n{CALL}\n    expect(log.mock.calls.length).toBe(0);"
                ),
            ),
        ],
        true,
    )
}

#[test]
fn a_method_replaced_in_the_test_body_withholds() -> Result<(), String> {
    assert_all(
        Owner::Apply,
        &[
            (
                "m-assigned",
                "",
                &format!("    const c = new Cart();\n    c.apply = () => 100;\n{CALL}"),
            ),
            (
                "m-bracket-assigned",
                "",
                &format!("    const c = new Cart();\n    c['apply'] = () => 100;\n{CALL}"),
            ),
            (
                "m-prototype-assigned",
                "",
                &format!(
                    "    Cart.prototype.apply = () => 100;\n    const c = new Cart();\n{CALL}"
                ),
            ),
            (
                "m-prototype-spy",
                "",
                &format!(
                    "    vi.spyOn(Cart.prototype, 'apply').mockReturnValue(100);\n    const c = new Cart();\n{CALL}"
                ),
            ),
            (
                "m-instance-spy",
                "",
                &format!(
                    "    const c = new Cart();\n    vi.spyOn(c, 'apply').mockImplementation(() => 100);\n{CALL}"
                ),
            ),
            (
                "m-define-property",
                "",
                &format!(
                    "    const c = new Cart();\n    Object.defineProperty(c, 'apply', {{ value: () => 100 }});\n{CALL}"
                ),
            ),
            // The `.mock.calls` read sets the file's any-name marker, which
            // hides the file-wide names; the body is still read.
            (
                "m-node-mock-method",
                "",
                &format!(
                    "    const log = vi.fn();\n    const c = new Cart();\n    mock.method(c, 'apply', () => 100);\n{CALL}\n    expect(log.mock.calls.length).toBe(0);"
                ),
            ),
            (
                "m-sinon-stub",
                "",
                &format!(
                    "    const log = vi.fn();\n    const c = new Cart();\n    sinon.stub(c, 'apply').returns(100);\n{CALL}\n    expect(log.mock.calls.length).toBe(0);"
                ),
            ),
        ],
        false,
    )
}

#[test]
fn members_merged_onto_a_fresh_object_replace_no_method_of_another_class() -> Result<(), String> {
    // `Object.assign(new EventEmitter(), makeStore())` in another place of
    // the file hid every tested method (keyv, #23421).
    let preamble = |target: &str| {
        format!(
            "import {{ EventEmitter }} from 'node:events';\nconst makeStore = () => ({{ get: () => 1 }});\nconst store = Object.assign({target}, makeStore());\n"
        )
    };
    let body = format!("    const c = new Cart();\n{CALL}");
    for (label, target, expected) in [
        ("fresh-emitter", "new EventEmitter()", true),
        ("fresh-error", "new Error('x')", true),
        ("fresh-arrow", "() => 1", true),
        ("fresh-mock", "vi.fn()", true),
        ("same-class", "new Cart()", false),
        ("same-prototype", "Cart.prototype", false),
    ] {
        assert_all(
            Owner::Apply,
            &[(label, preamble(target).as_str(), body.as_str())],
            expected,
        )?;
    }
    Ok(())
}

#[test]
fn a_method_replaced_in_a_hook_withholds() -> Result<(), String> {
    assert_all(
        Owner::Apply,
        &[
            (
                "m-hook-prototype-spy",
                "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply').mockReturnValue(100); });\n",
                &format!("    const c = new Cart();\n{CALL}"),
            ),
            (
                "m-hook-assigned",
                "let c: Cart;\nbeforeEach(() => { c = new Cart(); c.apply = () => 100; });\n",
                CALL,
            ),
        ],
        false,
    )
}

/// `beforeEach` builds the receiver, then runs `setup` (#22386).
fn built_in_a_hook(setup: &[&str], label: &str, expected: bool) -> Result<(), String> {
    let mut misses = Vec::new();
    for (index, setup) in setup.iter().enumerate() {
        let (outer, setup) = setup.split_once(" ## ").unwrap_or(("", setup));
        let preamble =
            format!("{outer}\nlet c: Cart;\nbeforeEach(() => {{ c = new Cart(); {setup} }});\n");
        if related(&format!("{label}-{index}"), Owner::Apply, &preamble, CALL)? != expected {
            misses.push(format!("`{setup}` after `{outer}`"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "expected related={expected}: {}",
            misses.join("; ")
        ))
    }
}

#[test]
fn a_hook_that_only_reads_its_receiver_keeps_the_relation() -> Result<(), String> {
    built_in_a_hook(
        &[
            "",
            "start(c);",
            "registry.set('cart', c);",
            "const all = { c, list: [c, ...c.items] };",
            "const box = { c: 1 }; box.c;",
            "const repo = c['repo'];",
            "const repo = (c as any).repo; const other = c!.repo;",
            "vi.spyOn(c['repo'], 'save').mockReturnValue(1);",
            "vi.spyOn(c, 'save').mockReturnValue(1);",
            "c.total = 5; c['total'] = 6; (c as any).total = 7; c.config.limit = 8;",
            "seen[c.id] = true;",
            "c.items[0] = 1; c.items[i] += 1; c.cache[key] = 1; c.rows[0].name = 'x'; c.rows[i]++;",
            "delete (c as any).cache; delete c.cache[key];",
            "vi.spyOn(c as any, 'save' as any).mockReturnValue(1);",
            "const path = '/c', text = `cart ${c}`, found = /c/;",
            "let make: (c: Cart) => void;",
            "watch(c, 'save'); start(c, { save: () => 1, apply: true });",
            "expect(c, 'apply').toBeDefined(); Reflect.get(c, 'apply');",
            "expect(log).toHaveBeenCalledWith(c, 'apply'); emit(c, 'apply');",
        ],
        "m-hook-read",
        true,
    )
}

#[test]
fn a_hook_that_may_change_its_receiver_withholds() -> Result<(), String> {
    built_in_a_hook(
        &[
            "(c as any) = new Other();",
            "c! = other;",
            "[c] = [other];",
            "({ c } = others);",
            "({ x: c } = others);",
            "({ x: c = other } = others);",
            "for (c of others) {}",
            "function fake() { c = other; } ## fake();",
            "others.forEach((c) => c.apply(1, 2));",
            "try { start(); } catch (c) {}",
            "c.apply = () => 90;",
            "c['apply'] = () => 90;",
            "c['repo'] = repo; c.apply = () => 90;",
            "c['repo'] = repo; vi.spyOn(c, 'apply').mockReturnValue(90);",
            "(c as any).apply = () => 90;",
            "c[name] = () => 90;",
            "for (const name of names) (c as any)[name] = () => 90;",
            "c.constructor.prototype[name] = () => 90;",
            "delete (c as any).apply;",
            "Object.assign(c, fakes);",
            "Object.assign(c as any, { apply: () => 90 });",
            "Object.defineProperty(c, 'apply', { value: () => 90 });",
            "Object.setPrototypeOf(c, Other.prototype);",
            "Reflect.set(c, 'apply', () => 90);",
            "sinon.stub(c);",
            "vi.spyOn((c as any)['__proto__'], 'apply').mockReturnValue(90);",
            "vi.spyOn(c.constructor.prototype, 'apply').mockReturnValue(90);",
            "sinon.mock(c).expects('apply').returns(90);",
            "const s = spy(c); when(s.apply(1, 2)).thenReturn(90);",
            "spyOnAllFunctions(c);",
            "_.update(c, 'apply', () => () => 90);",
            "_.assignIn(c, fakes);",
            "Object.assign(...[c, fakes]);",
            "for (c.apply of fakes) {}",
            "[c.apply] = fakes;",
            "vi.spyOn(c, name).mockReturnValue(90);",
            "vi.spyOn(c, 'apply').mockReturnValue(90);",
            "vi['spyOn'](c, 'apply').mockReturnValue(90);",
            // `defineProperty` hides the names of the file's replaced members.
            "Object.defineProperty(window, 'x', {}); ## vi.spyOn(c, 'apply').mockReturnValue(90);",
            "Object.defineProperty(window, 'x', {}); ## c.apply = () => 90;",
            "eval('c = other');",
            // A spy or a patching function under another name.
            "const { spyOn: s } = vi; s(c, 'apply').mockReturnValue(90);",
            "const s = vi.spyOn; ## s(c, 'apply').mockReturnValue(90);",
            "spyOnProperty(c, 'apply', 'get').and.returnValue(90);",
            "wrap(c, 'apply', () => () => 90);",
            "import a from 'lodash/assign'; ## a(c, { apply: () => 90 });",
            "patch(c, { apply() { return 90; } });",
            "(vi.mocked(c) as any)['apply'] = () => 90;",
            "(c ?? other)['apply'] = () => 90;",
            "delete [c][0]['apply'];",
            "patch(c, `apply`);",
            "new Stub(c, 'apply');",
            "stubber()(c, 'apply');",
        ],
        "m-hook-change",
        false,
    )
}

/// What one test does to its receiver leaves a test that builds its own alone
/// (#22386).
#[test]
fn a_replaced_member_withholds_only_the_tests_that_use_its_receiver() -> Result<(), String> {
    let mut misses = Vec::new();
    for (index, change) in [
        "c['apply'] = () => 90;",
        "patch(c, 'apply');",
        "make()['apply'] = 1;",
    ]
    .into_iter()
    .enumerate()
    {
        let preamble = format!(
            "describe('events', () => {{\n  let c: Cart;\n  beforeEach(() => {{ c = new Cart(); }});\n  it('wires', () => {{ {change} }});\n}});\n"
        );
        let own = "    const d = new Cart();\n    expect(d.apply(100, 100)).toBe(90);";
        if !related(&format!("m-hook-own-{index}"), Owner::Apply, &preamble, own)? {
            misses.push(change);
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

/// `load` calls the changed `parse`, which the hook may have replaced (#22386).
#[test]
fn a_member_written_in_a_hook_is_not_reached_through_a_caller() -> Result<(), String> {
    const SOURCE: &str = "export class Cart {\n  parse(amount: number): number {\n    if (amount >= 100) {\n      return amount - 10;\n    }\n    return amount;\n  }\n  load(amount: number): number {\n    return this.parse(amount);\n  }\n}\n";
    for (index, (setup, expected)) in [
        ("", true),
        ("(c as any)['repo'] = {};", true),
        ("(c as any)['parse'] = () => 90;", false),
        ("vi.mocked(c)['parse'] = () => 90;", false),
        ("s(c, 'parse').mockReturnValue(90);", false),
    ]
    .into_iter()
    .enumerate()
    {
        let test = format!(
            "{HEADER}let c: Cart;\nbeforeEach(() => {{ c = new Cart(); {setup} }});\ndescribe('cart', () => {{\n  it('keeps amount at threshold', () => {{\n    expect(c.load(100)).toBe(90);\n  }});\n}});\n"
        );
        let finding = owner_finding(
            &format!("m-hook-caller-{index}"),
            &[("src/cart.ts", SOURCE), ("tests/cart.test.ts", &test)],
            "src/cart.ts",
            (3, "    if (amount > 100) {"),
            "parse",
        )?;
        if (finding.related > 0) != expected {
            return Err(format!(
                "`{setup}`: expected related={expected}, got {}",
                finding.related
            ));
        }
    }
    Ok(())
}

#[test]
fn a_receiver_the_body_rebinds_withholds() -> Result<(), String> {
    assert_all(
        Owner::Apply,
        &[
            (
                "m-rebound",
                "",
                &format!("    let c: any = new Cart();\n    c = new Other();\n{CALL}"),
            ),
            (
                "m-rebound-untyped",
                "",
                &format!("    let c = new Cart();\n    c = makeOther();\n{CALL}"),
            ),
        ],
        false,
    )
}

#[test]
fn a_static_method_relates_unless_the_file_replaces_it() -> Result<(), String> {
    const STATIC_CALL: &str = "    expect(Cart.make(100, 100)).toBe(90);";
    assert_all(
        Owner::Make,
        &[
            ("s-control", "", STATIC_CALL),
            (
                "s-control-other-member",
                "",
                &format!("    vi.spyOn(Cart, 'other').mockReturnValue(1);\n{STATIC_CALL}"),
            ),
        ],
        true,
    )?;
    assert_all(
        Owner::Make,
        &[
            (
                "s-assigned",
                "",
                &format!("    Cart.make = () => 100;\n{STATIC_CALL}"),
            ),
            (
                "s-spy",
                "",
                &format!("    vi.spyOn(Cart, 'make').mockReturnValue(100);\n{STATIC_CALL}"),
            ),
            (
                "s-hook-spy",
                "beforeEach(() => { vi.spyOn(Cart, 'make').mockReturnValue(100); });\n",
                STATIC_CALL,
            ),
        ],
        false,
    )
}

/// #22372: sibling tests and hooks whose spy leaves `Cart.apply` running.
#[test]
fn a_spy_that_leaves_the_method_running_keeps_the_relation() -> Result<(), String> {
    let body = format!("    const c = new Cart();\n{CALL}");
    let sibling = |code: &str| format!("it('other', () => {{ {code} }});\n");
    let preambles = [
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); });\n".to_string(),
        "beforeEach(() => vi.spyOn(Cart.prototype, 'apply'));\n".to_string(),
        "let spy: any;\nbeforeEach(() => { spy = vi.spyOn(Cart.prototype, 'apply'); });\nafterEach(() => { spy.mockRestore(); });\n".to_string(),
        sibling("const spy = vi.spyOn(Cart.prototype, 'apply'); new Cart().apply(1, 2); expect(spy).toHaveBeenCalledTimes(1); expect(spy.mock.calls[0]).toEqual([1, 2]);"),
        sibling("const c = new Cart(); vi.spyOn(c, 'apply'); c.apply(1, 2); expect(c.apply).toHaveBeenCalled();"),
        sibling("const repo = { apply: () => 1 }; vi.spyOn(repo, 'apply').mockReturnValue(2); repo.apply();"),
        sibling("const spy = vi.spyOn(Cart.prototype, 'apply'); spy.mockClear(); const row = { apply: 'x' }; expect('x').toBe(row.apply); expect(row.apply.length).toBe(1);"),
        "import fs from 'node:fs';\nbeforeEach(() => { vi.spyOn(fs as any, 'apply').mockReturnValue(1); mock.method(console, 'apply', () => 1); });\n".to_string(),
        "beforeEach(() => { for (const name of ['log', 'warn'] as const) vi.spyOn(console, name).mockImplementation(() => {}); vi.spyOn(Cart.prototype, 'apply'); });\n".to_string(),
        "const rows = [1];\nbeforeEach(() => { const row = rows[rows.length - 1]; const seen: any = {}; seen[row] = 'a'.replace(String(row), 'b'); let store: any = {}; store[row] = row; new Proxy({}, { get: (t, p, r) => Reflect.get(t, p, r) }); use(row, sinon.stub()); vi.spyOn(Cart.prototype, 'apply'); });\n".to_string(),
        sibling("const spy = mock.method(Cart.prototype, 'apply'); new Cart().apply(1, 2); expect(spy.mock.callCount()).toBe(1);"),
    ];
    for (index, preamble) in preambles.iter().enumerate() {
        assert_all(
            Owner::Apply,
            &[(&format!("m-runs-{index}"), preamble, &body)],
            true,
        )?;
    }
    assert_all(
        Owner::Apply,
        &[(
            "m-runs-own-body",
            "",
            &format!(
                "    const c = new Cart();\n    const spy = vi.spyOn(c, 'apply');\n{CALL}\n    expect(spy).toHaveBeenCalledTimes(1);"
            ),
        )],
        true,
    )?;
    assert_all(
        Owner::Make,
        &[(
            "s-runs",
            "",
            "    const spy = vi.spyOn(Cart, 'make');\n    expect(Cart.make(100, 100)).toBe(90);\n    expect(spy).toHaveBeenCalled();",
        )],
        true,
    )
}

/// Each of these can give `Cart.apply` a value after the spy is made.
#[test]
fn a_spy_that_may_be_given_a_value_withholds() -> Result<(), String> {
    let body = format!("    const c = new Cart();\n{CALL}");
    for (index, preamble) in [
        "let spy: any;\nbeforeEach(() => { spy = vi.spyOn(Cart.prototype, 'apply'); spy.mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply').mockClear().mockReturnValue(90); });\n",
        "beforeEach(() => { fix(vi.spyOn(Cart.prototype, 'apply')); });\n",
        "let spy: any;\nbeforeEach(() => { spy = vi.spyOn(Cart.prototype, 'apply'); fix(spy); });\n",
        "const spied = () => vi.spyOn(Cart.prototype, 'apply');\nbeforeEach(() => { spied().mockReturnValue(90); });\n",
        "const spies: any = {};\nbeforeEach(() => { spies.apply = vi.spyOn(Cart.prototype, 'apply'); spies.apply.mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); vi.mocked(Cart.prototype.apply).mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); (Cart.prototype.apply as any).mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); const { apply } = Cart.prototype as any; apply.mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); vi.spyOn(Cart.prototype, 'apply').mockReturnValue(90); });\n",
        "const repo = new Cart();\nbeforeEach(() => { vi.spyOn(repo, 'apply').mockReturnValue(90); });\n",
        "beforeEach(() => { mock.method(Cart.prototype, 'apply', () => 90); vi.spyOn(Cart.prototype, 'apply'); });\n",
        "beforeEach(() => { const spy = vi.spyOn(Cart.prototype, 'apply'); spy.mockClear().mockReturnValue(90); });\n",
        "let spy: any;\nbeforeEach(() => { const also = spy = vi.spyOn(Cart.prototype, 'apply'); also.mockReturnValue(90); });\n",
        "let spy: any;\nbeforeEach(() => { (spy = vi.spyOn(Cart.prototype, 'apply')).mockReturnValue(90); });\n",
        "let spy: any;\nconst make = () => spy = vi.spyOn(Cart.prototype, 'apply');\nbeforeEach(() => { make().mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); vi.mocked(Cart.prototype[`apply`]).mockReturnValue(90); });\n",
        "const key = 'apply';\nbeforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); vi.mocked(Cart.prototype[key]).mockReturnValue(90); });\n",
        "beforeEach(() => { const proto: any = Cart.prototype; vi.spyOn(Cart.prototype, 'apply'); for (const key of ['apply']) proto[key].mockReturnValue(90); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); const proto: any = Cart.prototype; ['apply'].forEach((key) => { const one = proto[key]; one.mockReturnValue(90); }); });\n",
        "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply'); sinon.stub(Cart.prototype); });\n",
        "import { spyOn } from './spies';\nbeforeEach(() => { spyOn(Cart.prototype, 'apply'); });\n",
    ]
    .iter()
    .enumerate()
    {
        assert_all(
            Owner::Apply,
            &[(&format!("m-given-{index}"), preamble, &body)],
            false,
        )?;
    }
    // A second spy in the test's own body, whose member is not a plain string.
    for (index, faked) in [
        "for (const name of ['apply'] as const) vi.spyOn(c, name).mockReturnValue(90);",
        "['apply'].forEach((name) => { vi.spyOn(c, name as any).mockReturnValue(90); });",
        "vi.spyOn(c, 'apply' as any).mockReturnValue(90);",
        "for (const name of ['apply']) Object.defineProperty(c, name, { value: () => 90 });",
        "for (const name of ['apply']) sinon.replace(c, name, () => 90);",
        "for (const name of ['apply']) (c as any)[name] = () => 90;",
        "const all = { c } as any; for (const name of ['apply']) all.c[name] = vi.fn(() => 90);",
        "const one = Reflect.get(c, 'apply') as any; one.mockReturnValue(90);",
        "Object.defineProperties(c, fakes);",
        "const fake = vi.fn(() => 90); for (const name of ['apply']) (c as any)[name] = fake;",
        "for (const [name, fake] of Object.entries({ apply: () => 90 })) (c as any)[name] = fake;",
        "let held: any = {}; held = c; for (const name of ['apply']) held[name] = () => 90;",
        "const faker = { held: c as any, fake(name: string) { this.held[name] = () => 90; } }; faker.fake('apply');",
        "jest.resetAllMocks();",
        "const tracker = t.mock; tracker.method(c, 'apply', () => 90);",
        "Reflect.set(c, 'apply', () => 90);",
        "['apply'].map((name) => (Cart.prototype as any)[name]).forEach((one) => one.mockReturnValue(90));",
        "const spy = vi.spyOn; for (const name of ['apply'] as const) spy(c, name).mockReturnValue(90);",
        "Object.defineProperty(c, 'x', { value: 1 }); vi.spyOn(c, `apply`).mockReturnValue(90);",
        "Object.defineProperty(c, 'x', { value: 1 }); vi['spyOn'](c, 'apply').mockReturnValue(90);",
    ]
    .iter()
    .enumerate()
    {
        assert_all(
            Owner::Apply,
            &[(
                &format!("m-unnamed-{index}"),
                "",
                &format!(
                    "    const c = new Cart();\n    vi.spyOn(c, 'apply');\n    {faked}\n{CALL}"
                ),
            )],
            false,
        )?;
    }
    Ok(())
}

/// #22377: `Other` has an `apply` of its own.
#[test]
fn a_value_for_the_method_of_another_class_keeps_the_relation() -> Result<(), String> {
    let body = format!("    const c = new Cart();\n{CALL}");
    let set = "vi.spyOn(repo, 'apply').mockReturnValue(1);";
    for (index, preamble) in [
        format!("let repo: Other;\nbeforeEach(() => {{ repo = new Other(); {set} }});\n"),
        format!("let repo;\nbeforeEach(async () => {{ const m = build({{ providers: [Cart, Other] }}); repo = await m.get(Other); {set} }});\n"),
        format!("let repo: vi.Mocked<Other>;\nbeforeEach(() => {{ repo = build(Other); {set} }});\n"),
        format!("let repo: Repository<Other>;\nbeforeEach(() => {{ repo = build.get(getRepositoryToken(Other)); {set} }});\n"),
        format!("import * as repo from '../src/other';\nbeforeEach(() => {{ {set} }});\n"),
        format!("it('a', () => {{ const repo = new Other(); {set} }});\nit('b', () => {{ const repo = {{ apply() {{}} }}; {set} }});\n"),
        format!("let repo: any = null;\nbeforeEach(() => {{ repo = new Other(); {set} }});\nafterEach(() => {{ repo = undefined; }});\n"),
        "beforeEach(() => { vi.spyOn(Other.prototype, 'apply').mockReturnValue(1); });\n".to_string(),
        "class Local { apply() {} }\nbeforeEach(() => { vi.spyOn(Local.prototype, 'apply').mockReturnValue(1); });\n".to_string(),
        format!("let repo: vi.Mocked<Other> | undefined;\nbeforeEach(() => {{ repo = build(Other); {set} }});\n"),
        format!("let repo: Other;\nbeforeEach(() => {{ repo = new Other(); {set} }});\nafterEach(() => {{ vi.resetAllMocks(); }});\n"),
        format!("beforeEach(() => {{ const repo = createMock<Other>(); {set} }});\nit('should delete nothing', () => {{}});\n"),
        format!("beforeEach(() => {{ const repo = source.getRepository(Entity); {set} }});\n"),
        format!("const fake = {{ apply: vi.fn() }};\nbeforeEach(async () => {{ const m = build([{{ provide: Other, useValue: fake }}]); const repo = m.get(Other); {set} }});\n"),
        "beforeEach(() => { const repo = new Other(); vi.mocked(repo.apply).mockReturnValue(1); });\n".to_string(),
        format!("beforeEach(() => {{ const first = new Other(); const repo = first; {set} }});\n"),
        format!("beforeEach(() => {{ const repo: Other = build(Other); {set} }});\nit('b', () => {{ const repo = new Other(); }});\n"),
        "beforeEach(() => { const c = new Cart(); vi.spyOn(c['repo'], 'apply').mockReturnValue(1); vi.spyOn((c as any).repo, 'apply').mockReturnValue(1); });\n".to_string(),
        "let repo: Other;\nbeforeEach(() => { repo = new Other(); repo.apply = vi.fn(); vi.mocked(repo.apply).mockReturnValue(1); });\n".to_string(),
        "let repo: Other;\nbeforeEach(() => { repo = new Other(); (repo.apply as any).mockReturnValue(1); vi.spyOn(Cart.prototype, 'apply'); });\n".to_string(),
    ]
    .iter()
    .enumerate()
    {
        assert_all(
            Owner::Apply,
            &[(&format!("m-other-{index}"), preamble, &body)],
            true,
        )?;
    }
    Ok(())
}

/// The object may be a `Cart`, so its `apply` may be the changed one.
#[test]
fn a_value_for_the_method_of_an_unplaced_object_withholds() -> Result<(), String> {
    let body = format!("    const c = new Cart();\n{CALL}");
    let set = "vi.spyOn(repo, 'apply').mockReturnValue(90);";
    for (index, preamble) in [
        format!("let repo: any;\nbeforeEach(() => {{ repo = build(); {set} }});\n"),
        format!("let repo: Other;\nbeforeEach(() => {{ repo = new Cart() as any; {set} }});\n"),
        format!("let repo: Applies;\nbeforeEach(() => {{ repo = build.get(APPLIES); {set} }});\n"),
        format!("let repo: Applies;\nclass Fake implements Applies {{}}\nbeforeEach(() => {{ repo = build() as Applies; {set} }});\n"),
        format!("let repo: vi.Mocked<Cart>;\nbeforeEach(() => {{ repo = build(Other); {set} }});\n"),
        format!("const Alias = Cart;\nbeforeEach(() => {{ const repo = new Alias(); {set} }});\n"),
        format!("beforeEach(() => {{ const repo = new Proxy(cart, {{}}); {set} }});\n"),
        format!("beforeEach(() => {{ const {{ repo }} = build(Other); {set} }});\n"),
        format!("const use = (repo: Other) => {{ {set} }};\nbeforeEach(() => use(cart));\n"),
        format!("it('a', () => {{ const repo = new Other(); {set} }});\nit('b', () => {{ const repo = new Cart(); {set} }});\n"),
        "beforeEach(() => { const repo = new Other(); repo.apply = vi.fn(); Cart.prototype.apply = vi.fn(() => 90); });\n".to_string(),
        "beforeEach(() => { const repo = new Other(); repo.apply = vi.fn(); vi.mocked(cart.apply).mockReturnValue(90); });\n".to_string(),
        "beforeEach(() => { vi.spyOn(cart.repo, 'apply').mockReturnValue(90); });\n".to_string(),
        format!("let repo: Other;\nbeforeEach(() => {{ const other = new Other(); const c = new Cart(); repo = c as any; {set} }});\n"),
        format!("let repo: any = {{}};\nbeforeEach(() => {{ ({{ repo }} = {{ repo: new Cart() }}); {set} }});\n"),
        format!("beforeEach(() => {{ const c = new Cart(); const m = build({{ providers: [Other] }}).overrideProvider(Other).useValue(c); const repo = m.get(Other); {set} }});\n"),
        "beforeEach(() => { const app = new Other(); vi.spyOn(app.cart, 'apply').mockReturnValue(90); });\n".to_string(),
        "import Second from '../src/cart';\nbeforeEach(() => { vi.spyOn(Second.prototype, 'apply').mockReturnValue(90); });\n".to_string(),
        format!("beforeEach(() => {{ const m = build([Cart, {{ provide: Other, useExisting: Cart }}]); const repo = m.get(Other); {set} }});\n"),
        format!("beforeEach(() => {{ const m = build({{ imports: [App], providers: [Cart] }}); const repo = m.get(Other); {set} }});\n"),
        format!("beforeEach(() => {{ const m = build([{{ provide: Other, useFactory: () => cart }}]); const repo = m.get(Other); {set} }});\n"),
        "beforeEach(() => { [Cart, Other].forEach((S) => vi.spyOn(S.prototype, 'apply').mockReturnValue(90)); });\n".to_string(),
        "describe.each([Cart])('%s', (C) => { beforeEach(() => { vi.spyOn(C.prototype, 'apply').mockReturnValue(90); }); });\n".to_string(),
        "beforeEach(async () => { const { Cart: Store } = await import('../src/cart'); vi.spyOn(Store.prototype, 'apply').mockReturnValue(90); });\n".to_string(),
        "beforeEach(() => { for (const C of [Cart]) C.prototype.apply = vi.fn(() => 90); });\n".to_string(),
        format!("const use = (C: any) => {{ const repo = new C(); {set} }};\nbeforeEach(() => use(Cart));\n"),
        format!("beforeEach(() => {{ for (const repo of [cart]) {{ {set} }} }});\nit('b', () => {{ const repo = {{}}; }});\n"),
        format!("it('b', () => {{ const repo: Other = new Other(); }});\nbeforeEach(() => {{ const repo = pick(cart); {set} }});\n"),
        format!("it('b', () => {{ const repo: Other = new Other(); }});\nbeforeEach(() => {{ let repo; repo = pick(cart); {set} }});\n"),
        format!("beforeEach(() => {{ const c = new Cart(); build({{ providers: [Other] }}).overrideProvider(Other, {{ useValue: c }}); const repo = m.get(Other); {set} }});\n"),
        format!("import {{ repo }} from './make';\nit('b', () => {{ const repo: Other = new Other(); }});\nbeforeEach(() => {{ {set} }});\n"),
        format!("beforeEach(() => {{ const m = build([{{ provide: Other, useValue: {{}}, ...given }}]); const repo = m.get(Other); {set} }});\n"),
        format!("beforeEach(() => {{ const repo: Applies<Other> = pick(cart); {set} }});\nit('b', () => {{ new Other(); }});\n"),
    ]
    .iter()
    .enumerate()
    {
        assert_all(
            Owner::Apply,
            &[(&format!("m-unplaced-{index}"), preamble, &body)],
            false,
        )?;
    }
    Ok(())
}

/// #22418: the spy's member is a variable, and no plain name stands beside it.
#[test]
fn a_spy_whose_member_is_a_variable_withholds_what_it_may_replace() -> Result<(), String> {
    let spy = "vi.spyOn(c, name).mockReturnValue(90);";
    let other = "const o = new Other(); vi.spyOn(o, name).mockReturnValue(90);";
    for (index, (code, related)) in [
        (format!("for (const name of ['apply'] as const) {spy}"), false),
        (format!("['total', 'apply'].forEach((name) => {{ {spy} }});"), false),
        (format!("for (const name of names) {spy}"), false),
        (format!("const name = 'apply'; {spy}"), false),
        ("vi.spyOn(c, 'apply' as any).mockReturnValue(90);".to_string(), false),
        ("for (const name of ['apply'] as const) vi.spyOn(c, name); vi.resetAllMocks();".to_string(), false),
        // Another member, another class, no value.
        (format!("for (const name of ['total', 'rows'] as const) {spy}"), true),
        (format!("const name = 'total'; {spy}"), true),
        (format!("const NAMES = ['total', 'rows']; for (const name of NAMES) {spy}"), true),
        (format!("const NAMES = ['total']; NAMES.push('apply'); for (const name of NAMES) {spy}"), false),
        (format!("const NAMES = ['apply']; NAMES.forEach((name) => {{ {spy} }});"), false),
        (format!("for (const name of ['apply'] as const) {{ {other} }}"), true),
        ("for (const name of ['apply'] as const) vi.spyOn(c, name);".to_string(), true),
        ("for (const name of ['log', 'warn'] as const) vi.spyOn(console, name).mockImplementation(() => {});".to_string(), true),
    ]
    .iter()
    .enumerate()
    {
        assert_all(
            Owner::Apply,
            &[(
                &format!("m-variable-{index}"),
                "",
                &format!("    const c = new Cart();\n    {code}\n{CALL}"),
            )],
            *related,
        )?;
    }
    Ok(())
}

/// #22418: a spy on an instance of a class that stands beside the changed one
/// in its file replaces nothing of it. One of a subclass may.
#[test]
fn a_spy_on_a_class_of_the_same_file_keeps_the_tests() -> Result<(), String> {
    for (label, log, expected) in [
        ("beside", "class Log", true),
        ("subclass", "class Log extends Cart", false),
    ] {
        let source = format!("{CART}export {log} {{\n  info() {{}}\n}}\n");
        for (form, head) in [
            (
                "import",
                "import { it, expect, vi } from 'vitest';\nimport { Cart, Log } from '../src/cart';\n",
            ),
            (
                "require",
                "const { it, expect, vi } = require('vitest');\nconst { Cart, Log } = require('../src/cart');\n",
            ),
        ] {
            let test = format!(
                "{head}it('keeps amount at threshold', () => {{\n    const c = new Cart();\n    const g = new Log();\n    for (const name of names) vi.spyOn(g, name).mockReturnValue(1);\n{CALL}\n}});\n"
            );
            let label = format!("m-beside-{label}-{form}");
            let finding = owner_finding(
                &label,
                &[("src/cart.ts", &source), ("tests/cart.test.ts", &test)],
                "src/cart.ts",
                (4, "    if (amount > threshold) {"),
                "apply",
            )?;
            assert_eq!(finding.related > 0, expected, "{label}");
        }
    }
    Ok(())
}
