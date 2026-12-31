//! RIPR-SPEC-0027 / #21708: a method of a module-level object literal is read
//! as a function that a test calls through the object. Every case runs
//! `ripr check`, the production path.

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

/// `limit` is the boundary: only a call with equal arguments tells
/// `data <= limit` from `data < limit`.
const OBJECT: &str = "{
  keyword: 'maximum',
  code(data: number, limit: number): boolean {
    return data <= limit;
  },
}";

/// The one finding for `<=` becoming `<` in `module`, tested by `test`.
fn finding_of(module: &str, test: &str) -> Result<Value, String> {
    let at = module
        .lines()
        .position(|line| line.contains("<="))
        .ok_or("the module has no `<=`")?;
    let old = module.lines().nth(at).ok_or("no edited line")?;
    finding_of_edit(module, old, &old.replace("<=", "<"), test)
}

/// The one finding for the line `old` of `module` becoming `new`.
fn finding_of_edit(module: &str, old: &str, new: &str, test: &str) -> Result<Value, String> {
    let findings = findings_of_edit(module, old, new, test)?;
    match findings.as_slice() {
        [finding] => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {findings:?}")),
    }
}

/// The findings for each line `old` of `module` becoming `new`.
fn findings_of_edit(module: &str, old: &str, new: &str, test: &str) -> Result<Vec<Value>, String> {
    findings_of_edits(module, &[(old, new)], test)
}

/// The findings for each line of `module` that `pairs` gives a new text.
fn findings_of_edits(
    module: &str,
    pairs: &[(&str, &str)],
    test: &str,
) -> Result<Vec<Value>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-object-methods-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let mut edits: Vec<usize> = Vec::new();
    let mut hunks = String::new();
    for (line, at) in module.lines().zip(1..) {
        if let Some((old, new)) = pairs.iter().find(|(old, _)| *old == line) {
            edits.push(at);
            hunks.push_str(&format!("@@ -{at} +{at} @@\n-{old}\n+{new}\n"));
        }
    }
    let edited_module = pairs.iter().fold(module.to_string(), |text, (old, new)| {
        text.replace(old, new)
    });
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &edited_module)?;
    write_file(
        root,
        "src/m.test.ts",
        &format!("import {{ expect, it, vi }} from \"vitest\";\n{test}\n"),
    )?;
    // It takes effect only in a test that loads it.
    write_file(
        root,
        "src/patch.ts",
        "import { def } from \"./m\";\n(def as any).code = () => true;\n",
    )?;
    write_file(
        root,
        "src/alias.ts",
        "import { def } from \"./m\";\nconst other: any = def;\nother.code = () => true;\n",
    )?;
    write_file(
        root,
        "change.diff",
        &format!("diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n{hunks}"),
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
    let findings = report["findings"].as_array().cloned().unwrap_or_default();
    let lines: Vec<_> = findings
        .iter()
        .map(|finding| finding["probe"]["line"].as_u64())
        .collect();
    let edited: Vec<_> = edits.iter().map(|at| u64::try_from(*at).ok()).collect();
    if edits.is_empty() || lines != edited {
        return Err(format!("expected findings on lines {edits:?}: {report}"));
    }
    Ok(findings)
}

fn class_of(module: &str, test: &str) -> Result<String, String> {
    class_in(&finding_of(module, test)?)
}

fn class_of_edit(module: &str, old: &str, new: &str, test: &str) -> Result<String, String> {
    class_in(&finding_of_edit(module, old, new, test)?)
}

fn class_in(finding: &Value) -> Result<String, String> {
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

const NAMED: &str = "import { def } from \"./m\";\n";
const DEFAULT: &str = "import def from \"./m\";\n";
const AT_LIMIT: &str = "expect(def.code(3, 3)).toBe(true);";

fn test_file(import: &str, body: &str) -> String {
    format!("{import}it(\"reads\", () => {{ {body} }});")
}

#[test]
fn a_direct_call_of_an_object_method_is_read() -> Result<(), String> {
    for (module, import) in [
        (format!("export const def = {OBJECT};"), NAMED),
        (format!("export const def = {OBJECT} as const;"), NAMED),
        (format!("const def = {OBJECT};\nexport {{ def }};"), NAMED),
        (
            format!("const def = {OBJECT};\nexport default def;"),
            DEFAULT,
        ),
        (
            format!("const def = {OBJECT};\nexport {{ def as default }};"),
            DEFAULT,
        ),
    ] {
        for (body, expected) in [
            (AT_LIMIT, "exposed"),
            ("expect(def.code(1, 3)).toBe(true);", "weakly_exposed"),
        ] {
            assert_eq!(
                class_of(&module, &test_file(import, body))?,
                expected,
                "{module}\n{import}{body}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_method_that_may_be_replaced_earns_no_exact_credit() -> Result<(), String> {
    let object = |member: &str| OBJECT.replacen("  keyword", &format!("  {member}\n  keyword"), 1);
    for (module, body) in [
        (
            format!("export const def: any = {OBJECT};\ndef.code = () => true;"),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "export const def: any = {OBJECT};\nObject.assign(def, {{ code: () => true }});"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!("export const def: any = {OBJECT};\nfor (def.code of [() => true]) {{\n}}"),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "export const def: any = {OBJECT};\nconst again = def.valueOf();\nagain.code = () => true;"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "export const def: any = {};",
                object("init(this: any) { this.code = () => true; },")
            ),
            format!("def.init(); {AT_LIMIT}"),
        ),
        (
            format!(
                "export const def: any = {};",
                object("init() { const self: any = this; self.code = () => true; },")
            ),
            format!("def.init(); {AT_LIMIT}"),
        ),
        (
            format!(
                "export const def: any = {};\ndef.init();",
                object("init() { super.code = () => true; },")
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "export const def: any = {OBJECT};\ndef.__defineGetter__('code', () => () => true);"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "export const def: any = {OBJECT};\nObject.assign(exports.def, {{ code: () => true }});"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "import * as me from './m';\nexport const def: any = {OBJECT};\nme.def.code = () => true;"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!(
                "const def = {OBJECT};\nconst real = {{ code: () => true }};\nexport {{ def as other, real as def }};"
            ),
            AT_LIMIT.to_string(),
        ),
        (
            format!("export const def: any = {OBJECT};"),
            format!("vi.spyOn(def, 'code').mockReturnValue(true); {AT_LIMIT}"),
        ),
        (
            format!("export const def: any = {OBJECT};"),
            format!("def.code = () => true; {AT_LIMIT}"),
        ),
        (
            format!("export const def: any = {OBJECT};"),
            format!("Object.assign(def, {{ code: () => true }}); {AT_LIMIT}"),
        ),
    ] {
        let class = class_of(&module, &test_file(NAMED, &body))?;
        assert_ne!(class, "exposed", "{module}\n{body}");
    }
    Ok(())
}

#[test]
fn a_method_no_test_calls_keeps_its_object_as_owner() -> Result<(), String> {
    let module = format!("export const def = {OBJECT};");
    let finding = finding_of(
        &module,
        &test_file(NAMED, "expect(def.keyword).toBe('maximum');"),
    )?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    assert!(finding.to_string().contains("owner `def`"), "{finding}");
    Ok(())
}

/// The class for one edited line of `module`, written `old§new`.
fn edited_class(module: &str, test: &str) -> Result<String, String> {
    let marked = module.lines().find(|line| line.contains('§'));
    let (old, new) = marked
        .and_then(|line| line.split_once('§'))
        .ok_or("the module has no edited line")?;
    class_of_edit(&module.replacen(&format!("§{new}"), "", 1), old, new, test)
}

#[test]
fn a_method_never_lowers_what_its_object_earns() -> Result<(), String> {
    let outer = "export const def = {
  code(d: number) {
    return `${d} of x`;§    return `${d} in x`;
  },
  outer(d: number) { return this.code(d); },
};";
    let state = "export const def = {
  count: 0,
  code(d: number) {
    this.count = d + 1;§    this.count = d + 2;
  },
  get total() { return this.count; },
};";
    for (module, body) in [
        (state, "def.code(1); expect(def.total).toBe(2);"),
        (
            outer,
            "expect(def.outer(1)).toBe('1 of x'); }); it('weak', () => { expect(def.code(1)).toContain('1');",
        ),
    ] {
        let class = edited_class(module, &test_file(NAMED, body))?;
        assert_eq!(class, "exposed", "{module}\n{body}");
    }
    Ok(())
}

#[test]
fn a_test_through_another_member_stays_listed() -> Result<(), String> {
    let module = "export const def = {
  code(data: number, limit: number): boolean {
    return data <= limit;
  },
  outer(data: number): boolean { return this.code(data, 3); },
};";
    let body = "expect(def.outer(3)).toBe(true); }); it('bare', () => { def.code(1, 3);";
    let finding = finding_of(module, &test_file(NAMED, body))?;
    let related = finding["related_tests"].as_array();
    assert!(
        related.is_some_and(|tests| tests.iter().any(|test| test["name"] == "reads")),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_finding_keeps_the_id_of_its_object() -> Result<(), String> {
    let id = |name: &str, body: &str| -> Result<String, String> {
        let module = format!("export const {name} = {OBJECT};");
        let import = format!("import {{ {name} }} from \"./m\";\n");
        let finding = finding_of(&module, &test_file(&import, body))?;
        finding["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("no id: {finding}"))
    };
    let uncalled = id("max", "expect(max.keyword).toBe('maximum');")?;
    let tested = id("max", "expect(max.code(1, 3)).toBe(true);")?;
    let other = id("min", "expect(min.code(1, 3)).toBe(true);")?;
    assert_eq!(uncalled, tested);
    assert_ne!(tested, other);

    // Of two equal lines in one object, the first keeps the plain id.
    for (first, second) in [("code", "other"), ("other", "code"), ("a", "b"), ("b", "a")] {
        let method = |name: &str| {
            format!("  {name}(data: number, limit: number) {{\n    return data <= limit;\n  }},\n")
        };
        let module = format!(
            "export const def = {{\n{}{}}};",
            method(first),
            method(second)
        );
        let findings = findings_of_edit(
            &module,
            "    return data <= limit;",
            "    return data < limit;",
            &test_file(NAMED, &format!("expect(def.{first}(1, 3)).toBe(true);")),
        )?;
        let ids: Vec<_> = findings.iter().filter_map(|f| f["id"].as_str()).collect();
        assert!(
            matches!(ids.as_slice(), [plain, second] if *second == format!("{plain}.2")),
            "{first}, {second}: {ids:?}"
        );
    }
    Ok(())
}

#[test]
fn another_function_of_the_same_name_lends_no_credit() -> Result<(), String> {
    let module = format!("export const def: any = {OBJECT};");
    for body in [
        "const code = (a: number, b: number) => a >= b; expect(code(3, 3)).toBe(true); expect(def.code(1, 3)).toBe(true);",
        "const key = 'code'; vi.spyOn(def, key).mockReturnValue(true); expect(def.code(3, 3)).toBe(true);",
        "const key = 'code'; def[key] = () => true; expect(def.code(3, 3)).toBe(true);",
        "[def.code] = [() => true]; expect(def.code(3, 3)).toBe(true);",
    ] {
        let class = class_of(&module, &test_file(NAMED, body))?;
        assert_ne!(class, "exposed", "{body}");
    }
    let text = "export const def = {
  code(d: number) {
    return `${d} of x`;§    return `${d} in x`;
  },
};";
    for body in [
        "const x = { code: (d: number) => '1 of x' }; expect(x.code(1)).toBe('1 of x'); expect(def.code(1)).toContain('1');",
        "const mk = () => ({ def: { code: (d: number) => '1 of x' } }); expect(mk().def.code(1)).toBe('1 of x'); expect(def.code(1)).toContain('1');",
    ] {
        let class = edited_class(text, &test_file(NAMED, body))?;
        assert_ne!(class, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_value_only_handed_on_keeps_the_reading_of_the_object() -> Result<(), String> {
    // Each test passes on both versions: none looks at the changed argument
    // on an input that changes it.
    for (old, new, body) in [
        (
            "    to(n);",
            "    to(n, true);",
            "const to = vi.fn();\n  def.code(1, to);\n  expect(to.mock.calls[0][0]).toBe(1);",
        ),
        (
            "    to(n);",
            "    to(n + 1);",
            "let runs = 0;\n  def.code(1, () => { runs++; });\n  expect(runs).toBe(1);",
        ),
        (
            "    to.push(n);",
            "    to.push(n * 2);",
            "const to: number[] = [];\n  def.code(0, to);\n  expect(to).toEqual([0]);",
        ),
    ] {
        let module =
            format!("export const def = {{\n  code(n: number, to: any) {{\n{old}\n  }},\n}};\n");
        let test = format!("import {{ def }} from \"./m\";\nit(\"runs\", () => {{\n  {body}\n}});");
        let class = class_of_edit(&module, old, new, &test)?;
        assert_eq!(class, "weakly_exposed", "{new}");
    }
    Ok(())
}

#[test]
fn a_result_that_both_versions_give_earns_no_exact_credit() -> Result<(), String> {
    // `3 <= 3` and `3 < 3` differ, and the method still returns the same.
    for body in [
        "    data += 1;\n    return data <= limit;",
        "    if (data === limit) return true;\n    return data <= limit;",
        "    if (data <= limit) return true;\n    return true;",
        "    return data <= limit ? limit : data;",
    ] {
        let module = format!(
            "export const def = {{\n  code(data: number, limit: number) {{\n{body}\n  }},\n}};\n"
        );
        let result = match body {
            _ if body.contains("+=") => "false",
            _ if body.contains('?') => "3",
            _ => "true",
        };
        let check = format!("expect(def.code(3, 3)).toBe({result});");
        let class = class_of(&module, &test_file(NAMED, &check))?;
        assert_eq!(class, "weakly_exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_method_that_a_loaded_module_replaces_earns_no_exact_credit() -> Result<(), String> {
    let module = format!("export const def = {OBJECT};");
    for loaded in ["patch", "alias"] {
        let patched = format!("{NAMED}import \"./{loaded}\";\n");
        assert_eq!(
            class_of(&module, &test_file(&patched, AT_LIMIT))?,
            "weakly_exposed",
            "{loaded}"
        );
    }
    assert_eq!(class_of(&module, &test_file(NAMED, AT_LIMIT))?, "exposed");
    Ok(())
}

#[test]
fn what_the_run_of_a_method_does_not_know_earns_no_exact_credit() -> Result<(), String> {
    let returns = "    return data <= limit;";
    let method = |first: &str, after: &str| {
        format!(
            "export const def = {{\n  code(data: number, limit = 4) {{\n{first}\n{returns}\n  }},\n  most: 9,\n}};\n{after}"
        )
    };
    // `limit` is 9, not the default that an unread member would leave.
    let of_member = format!(
        "{NAMED}const most = def.most;\nit(\"reads\", () => {{ expect(def.code(4, most)).toBe(true); }});"
    );
    assert_eq!(class_of(&method("", ""), &of_member)?, "weakly_exposed");
    // `off()` changes the state through an inner object.
    let state = "const state = { on: { yes: 1 } };\nexport function off() { const on = state.on; on.yes = 0; }\n";
    let of_state = format!(
        "import {{ def, off }} from \"./m\";\nit(\"reads\", () => {{ off(); {AT_LIMIT} }});"
    );
    let module = method("    if (state.on.yes === 0) return true;", state);
    assert_eq!(class_of(&module, &of_state)?, "weakly_exposed");
    assert_eq!(
        class_of(&method("", ""), &test_file(NAMED, AT_LIMIT))?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_test_file_that_may_reach_the_object_otherwise_earns_no_exact_credit() -> Result<(), String> {
    let method = "code(data: number, limit: number) {\n    return data <= limit;\n  }";
    let object = format!("export const def: any = {{\n  {method},\n}};\n");
    let started = format!(
        "import {{ start }} from \"./start\";\nexport const def: any = {{\n  {method},\n  start,\n}};\n"
    );
    let started_inside = started.replace("  start,", "  start,\n  boot() { def.start(); },");
    let constant = format!("{object}export {{ def as\n  constant }};\n");
    let two_names = format!("{object}export {{ def as again }};\n");
    let write = "Object.assign(again, { code: () => true });\n";
    let rows = [
        (
            &two_names,
            format!("{NAMED}import {{ again }} from \"./m\";\n{write}"),
        ),
        (
            &object,
            format!("{NAMED}import {{ again }} from \"./barrel\";\n{write}"),
        ),
        (&object, format!("{NAMED}import \"@app/setup\";\n")),
        (
            &object,
            format!("{NAMED}const again = (await import(\"./m\"))[\"def\"];\n{write}"),
        ),
        (
            &object,
            format!("{NAMED}const again = require(\"./m\")[\"def\"];\n{write}"),
        ),
        (
            &object,
            format!(
                "{NAMED}const again = (await (vi as any)[\"importActual\"](\"./m\"))[\"def\"];\n{write}"
            ),
        ),
        (&started_inside, format!("{NAMED}def.boot();\n")),
        (
            &constant,
            format!(
                "{NAMED}import {{ constant }} from \"./m\";\nconstant[\"code\"] = () => true;\n"
            ),
        ),
        // `start` writes `code` through `this`, in its own module.
        (&started, format!("{NAMED}def.start();\n")),
    ];
    for (module, imports) in rows {
        assert_eq!(
            class_of(module, &test_file(&imports, AT_LIMIT))?,
            "weakly_exposed",
            "{imports}"
        );
    }
    for module in [&object, &two_names, &constant] {
        assert_eq!(
            class_of(module, &test_file(NAMED, AT_LIMIT))?,
            "exposed",
            "{module}"
        );
    }
    Ok(())
}

#[test]
fn text_beyond_ascii_moves_no_import() -> Result<(), String> {
    let module = format!("export const def: any = {OBJECT};");
    // Counted in letters, the later `import(..)` lies inside the imports.
    let note = format!("// {}\n{NAMED}", "\u{65e5}".repeat(20));
    let loads = "const all: any = await import(\"./m\");\nfor (const one of Object.values(all) as any[]) one[\"co\" + \"de\"] = () => true;\n";
    assert_eq!(
        class_of(&module, &test_file(&format!("{note}{loads}"), AT_LIMIT))?,
        "weakly_exposed"
    );
    assert_eq!(class_of(&module, &test_file(&note, AT_LIMIT))?, "exposed");
    Ok(())
}

#[test]
fn a_method_named_like_the_global_it_calls_earns_no_exact_credit() -> Result<(), String> {
    for called in ["isNaN", "bad"] {
        let module = format!(
            "const bad = (x: any) => isNaN(x);
export const def: any = {{
  isNaN(n: any) {{
    if (n > 100) return true;
    return n <= 3 ? true : !{called}(n * 50);
  }},
}};
"
        );
        let class = class_of_edit(
            &module,
            &format!("    return n <= 3 ? true : !{called}(n * 50);"),
            &format!("    return n < 3 ? true : !{called}(n * 50);"),
            &test_file(NAMED, "expect(def.isNaN(3)).toBe(true);"),
        )?;
        assert_eq!(class, "weakly_exposed", "{called}");
    }
    Ok(())
}

#[test]
fn two_changed_lines_are_seen_by_the_whole_edit() -> Result<(), String> {
    // Either line alone changes what `code(3, 3)` returns; together they do
    // not, and `code(3, 4)` sees neither.
    let module = "export const def = {
  code(data: number, limit: number) {
    const one = data <= limit;
    const two = data <= limit + 0;
    return one === two;
  },
};
";
    let first = (
        "    const one = data <= limit;",
        "    const one = data < limit;",
    );
    let second = (
        "    const two = data <= limit + 0;",
        "    const two = data < limit + 0;",
    );
    let test = test_file(NAMED, AT_LIMIT);
    for finding in findings_of_edits(module, &[first, second], &test)? {
        assert_ne!(class_in(&finding)?, "exposed", "{finding}");
    }
    Ok(())
}
