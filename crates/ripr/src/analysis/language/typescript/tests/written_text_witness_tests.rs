//! #21009 / RIPR-SPEC-0243, changed-line shapes: a changed piece of text that
//! only the changed line writes, seen in an exact expected value.

use super::*;

const SOURCE: &str = "export interface Opts { path?: string; note?: string; quiet?: boolean }\n\nexport function serialize(name: string, value: string, opts: Opts = {}): string {\n  let str = name + \"=\" + value;\n  if (opts.path) {\n    str += \"; Path=\" + opts.path;\n  }\n  if (opts.note) str += opts.note;\n  return str;\n}\n";
const LINE: usize = 6;

/// The class of `new` written over the `; Path=` line, under one test.
fn edited(label: &str, source: &str, new: &str, test_body: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let old = source
        .lines()
        .nth(LINE - 1)
        .ok_or("the fixture has the changed line")?
        .to_string();
    let source = source.replacen(&old, new, 1);
    ts_write_file(&root.join("src/serialize.ts"), &source)?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ serialize }} from \"../src/serialize\";\n\ntest(\"x\", () => {{\n{test_body}\n}});\n"
    );
    ts_write_file(&root.join("test/serialize.test.ts"), &test)?;
    let edit = |text: &str| crate::analysis::diff::ChangedLine {
        line: LINE,
        text: text.to_string(),
        new_side_line: LINE,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/serialize.ts"),
        added_lines: vec![edit(new)],
        removed_lines: vec![edit(&old)],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == LINE)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

const NEW: &str = "    str += \"; Route=\" + opts.path;";
const SEES_IT: &str = "  expect(serialize(\"a\", \"b\", { path: \"/x\" })).toBe(\"a=b; Path=/x\");";

#[test]
fn an_expected_value_that_shows_the_old_or_the_new_text_is_credited() -> Result<(), String> {
    for (label, body) in [
        ("text-direct", SEES_IT),
        // The test was updated together with the code.
        (
            "text-updated",
            "  expect(serialize(\"a\", \"b\", { path: \"/x\" })).toBe(\"a=b; Route=/x\");",
        ),
        (
            "text-stored",
            "  const r = serialize(\"a\", \"b\", { path: \"/x\" });\n  expect(r).toEqual(\"a=b; Path=/x\");",
        ),
    ] {
        assert_eq!(
            edited(label, SOURCE, NEW, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_does_not_show_the_changed_text_is_not_credited() -> Result<(), String> {
    for (label, body) in [
        // The branch does not run.
        (
            "text-absent",
            "  expect(serialize(\"a\", \"b\")).toBe(\"a=b\");",
        ),
        // The test hands the text in, so the result holds it either way.
        (
            "text-handed-in",
            "  expect(serialize(\"a\", \"b\", { note: \"; Path=/x\" })).toBe(\"a=b; Path=/x\");",
        ),
        (
            "text-partial",
            "  expect(serialize(\"a\", \"b\", { path: \"/x\" })).toContain(\"; Path=/x\");",
        ),
        (
            "text-negated",
            "  expect(serialize(\"a\", \"b\")).not.toBe(\"a=b; Path=/x\");",
        ),
        (
            "text-wrapped",
            "  expect(serialize(\"a\", \"b\", { path: \"/x\" }) || \"a=b; Path=/x\").toBe(\"a=b; Path=/x\");",
        ),
    ] {
        assert_ne!(
            edited(label, SOURCE, NEW, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn text_that_can_come_from_elsewhere_is_not_credited() -> Result<(), String> {
    let twice = SOURCE.replace("str += opts.note;", "str += \"; Path=\" + opts.note;");
    assert_ne!(
        edited("text-twice", &twice, NEW, SEES_IT)?,
        ExposureClass::Exposed
    );
    let other_case = SOURCE.replace("str += opts.note;", "str += \"; path=\".toUpperCase();");
    assert_ne!(
        edited("text-other-case", &other_case, NEW, SEES_IT)?,
        ExposureClass::Exposed
    );
    Ok(())
}

fn changed_texts_in(source: &str, line: usize, old: &str, new: &str) -> Option<Vec<String>> {
    let owners = extract_owners(Path::new("src/f.ts"), source);
    let owner = owners.iter().find(|owner| owner.name == "f")?;
    super::written_text_witness::changed_texts(owner, source, line, old, new)
}

/// `changed_texts` on its own: which edits of the line name a text.
#[test]
fn only_a_changed_piece_of_a_written_value_is_read() {
    let read = |old: &str, new: &str| {
        let source = format!(
            "export function f(a: string) {{\n  let out = \"\";\n  {new}\n  return out;\n}}\n"
        );
        changed_texts_in(&source, 3, old, new)
    };
    let found = |texts: &[&str]| {
        Some(
            texts
                .iter()
                .map(|text| text.to_string())
                .collect::<Vec<_>>(),
        )
    };
    for (old, new, texts) in [
        (
            "out += \"; Path=\" + a;",
            "out += \"\" + a;",
            &["; Path="][..],
        ),
        (
            "out = a ? \"left\" : \"right\";",
            "out = a ? \"up there\" : \"right\";",
            &["left", "up there"],
        ),
        (
            "out = `total: ${a}!`;",
            "out = `sum ${a}!`;",
            &["total: ", "sum "],
        ),
        ("return \"none\";", "return \"zero\";", &["none", "zero"]),
        // Only the longer text tells the versions apart.
        ("out += \"; Path=\";", "out += \"x; Path=\";", &["x; Path="]),
        ("out += \"x; Path=\";", "out += \"; Path=\";", &["x; Path="]),
    ] {
        assert_eq!(read(old, new), found(texts), "{old}");
    }
    for (old, new) in [
        // More of the line changed than the text.
        ("out += \"; Path=\" + a;", "out += \"; Way=\" + a.trim();"),
        // The same text in another letter case.
        ("out += \"; Path=\";", "out += \"; path=\";"),
        // Too short to be told apart.
        ("out += \"; \";", "out += \", \";"),
        // Not a piece of a written value.
        (
            "if (a === \"left\") out = a;",
            "if (a === \"down\") out = a;",
        ),
        ("out = pick(\"left\");", "out = pick(\"down\");"),
        ("console.log(\"left\");", "console.log(\"down\");"),
        // An escape reads differently from its spelling.
        ("out += \"a\\tb\";", "out += \"zzz\";"),
        ("out += \"zzz\";", "out += \"a\\tb\";"),
    ] {
        assert_eq!(read(old, new), None, "{old}");
    }
}

/// The texts named by an edit of the condition in `OLD`'s place.
fn switched(source: &str, old: &str, new: &str) -> Result<Option<Vec<String>>, String> {
    let (before, _) = source
        .split_once("OLD")
        .ok_or("the source holds the edited condition")?;
    let index = before.matches('\n').count();
    let source = source.replacen("OLD", new, 1);
    let now = source
        .lines()
        .nth(index)
        .ok_or("the edited line can be read")?;
    let was = now.replacen(new, old, 1);
    let owners = extract_owners(Path::new("src/f.ts"), &source);
    if !owners.iter().any(|owner| owner.name == "f") {
        return Err(format!("the source declares f: {source}"));
    }
    Ok(changed_texts_in(&source, index + 1, &was, now))
}

const GUARD: &str = "const LIMIT = 3;\nexport function f(a: { on?: boolean; kind?: string }) {\n  let out = \"\";\n  if (OLD) {\n    out += \"; HttpOnly\";\n  } else {\n    out += \"; Plain\";\n  }\n  return out;\n}\n";

#[test]
fn a_switched_condition_names_the_text_its_arms_write() -> Result<(), String> {
    let on = "; HttpOnly";
    let off = "; Plain";
    for (old, new, texts) in [
        ("a.on", "!a.on", &[on, off][..]),
        ("!a.on", "a.on", &[on, off]),
        ("a.on && a.kind", "!(a.on && a.kind)", &[on, off]),
        ("a.kind === \"x\"", "a.kind !== \"x\"", &[on, off]),
        ("a.kind != null", "a.kind == null", &[on, off]),
        ("a.on", "false", &[on]),
        ("a.on", "true", &[off]),
        ("false", "a.on", &[on]),
    ] {
        let expected: Vec<String> = texts.iter().map(|text| text.to_string()).collect();
        assert_eq!(switched(GUARD, old, new)?, Some(expected), "{old} -> {new}");
    }
    for (old, new) in [
        // `!` negates only the first operand.
        ("a.on && a.kind", "!a.on && a.kind"),
        // Both versions can run the same arm.
        ("a.on", "a.kind"),
        ("a.kind === \"x\"", "a.kind !== \"y\""),
        ("a.on && a.kind", "a.on || a.kind"),
    ] {
        assert_eq!(switched(GUARD, old, new)?, None, "{old} -> {new}");
    }
    Ok(())
}

#[test]
fn a_replaced_case_label_names_the_text_its_arm_writes() -> Result<(), String> {
    let source = |before: &str| {
        format!(
            "export function f(kind: string) {{\n  switch (kind) {{\n    case \"none\":\n      {before}\n    case OLD:\n      return \"SameSite=Lax\";\n    default:\n      return \"other\";\n  }}\n}}\n"
        )
    };
    assert_eq!(
        switched(&source("return \"zero\";"), "\"lax\"", "\"\"")?,
        Some(vec!["SameSite=Lax".to_string()])
    );
    // The case above runs on into this arm in both versions.
    assert_eq!(switched(&source(""), "\"lax\"", "\"\"")?, None);
    Ok(())
}

/// When an earlier decision can change what a later one reads, both versions
/// can write the text, so only an arm that never runs names it.
#[test]
fn a_negated_condition_on_kept_state_names_no_text() -> Result<(), String> {
    let guard = "if (OLD) {\n    out = \"first time\";\n  }";
    let body = |before: &str, guard: &str, after: &str| {
        format!(
            "{before}\nexport function f(a: any) {{\n  let out = \"\";\n  {guard}\n  {after}\n  return out;\n}}\n"
        )
    };
    let looped = format!("for (const one of a) {{\n  {guard}\n  }}");
    let nested = format!("a.forEach(() => {{\n  {guard}\n  }});");
    for (label, source) in [
        (
            "module variable",
            body("let seen = false;", guard, "seen = true;"),
        ),
        ("changed argument", body("", guard, "a.seen = true;")),
        (
            "changed collection",
            body("const seen = new Set();", guard, "seen.add(a);"),
        ),
        ("shared pattern", body("const seen = /x/g;", guard, "")),
        ("loop", body("", &looped, "")),
        ("nested function", body("", &nested, "")),
        (
            "recursion",
            body("", guard, "if (a.next) out += f(a.next);"),
        ),
    ] {
        assert_eq!(switched(&source, "a.seen", "!a.seen")?, None, "{label}");
        assert_eq!(
            switched(&source, "a.seen", "false")?,
            Some(vec!["first time".to_string()]),
            "{label}"
        );
    }
    let imported = body("import { once } from \"./once\";", guard, "");
    assert_eq!(switched(&imported, "once(a)", "!once(a)")?, None);
    let kept = body("", guard, "");
    assert_eq!(
        switched(&kept, "a.seen", "!a.seen")?,
        Some(vec!["first time".to_string()])
    );
    Ok(())
}

#[test]
fn an_expected_value_that_shows_the_text_of_a_switched_arm_is_credited() -> Result<(), String> {
    let edited_guard = |label: &str, new: &str, body: &str| {
        // Move the edited line onto the condition.
        let source = SOURCE.replacen("export interface", "\nexport interface", 1);
        edited(label, &source, new, body)
    };
    for new in ["  if (!opts.path) {", "  if (false) {"] {
        assert_eq!(
            edited_guard("arm-direct", new, SEES_IT)?,
            ExposureClass::Exposed,
            "{new}"
        );
        for body in [
            // The arm's text is handed in.
            "  expect(serialize(\"a\", \"b\", { note: \"; Path=/x\" })).toBe(\"a=b; Path=/x\");",
            // The expected value shows no text of the arm.
            "  expect(serialize(\"a\", \"b\")).toBe(\"a=b\");",
        ] {
            assert_ne!(
                edited_guard("arm-unseen", new, body)?,
                ExposureClass::Exposed,
                "{new}: {body}"
            );
        }
    }
    Ok(())
}
