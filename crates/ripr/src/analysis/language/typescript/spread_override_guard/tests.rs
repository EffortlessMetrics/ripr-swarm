#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::super::ts_members_written;
use super::*;

#[test]
fn reads_one_literal_field_after_a_spread_in_either_direction() {
    let dropped = SpreadOverride::read("  return { ...cfg, ok: true };", "  return { ...cfg };");
    assert_eq!(
        dropped
            .as_ref()
            .map(|o| (o.subject.as_str(), o.key.as_str(), o.literal.as_str())),
        Some(("cfg", "ok", "true"))
    );
    let added = SpreadOverride::read("return {...cfg, a: 1}", "return {...cfg, ok: \"y\", a: 1}");
    assert_eq!(added.map(|o| o.key), Some("ok".to_string()));
    // A quoted key, and a `//` inside a string, still read.
    let quoted = SpreadOverride::read(
        r#"return { ...cfg, url: "http://x", "ok": true };"#,
        r#"return { ...cfg, url: "http://x" };"#,
    );
    assert_eq!(quoted.map(|o| o.key), Some("ok".to_string()));
    for (old, new) in [
        // a replaced value, not a dropped field
        (
            "return { ...cfg, ok: true };",
            "return { ...cfg, ok: false };",
        ),
        // a non-literal value
        ("return { ...cfg, ok: flag };", "return { ...cfg };"),
        // no leading spread, or a spread of a non-identifier
        ("return { ok: true, ...cfg };", "return { ...cfg };"),
        ("return { ...load(), ok: true };", "return { ...load() };"),
        // a second spread could carry the key
        (
            "return { ...cfg, ok: true, ...more };",
            "return { ...cfg, ...more };",
        ),
        // a duplicate key
        (
            "return { ...cfg, ok: true, ok: false };",
            "return { ...cfg, ok: false };",
        ),
        // two fields
        ("return { ...cfg, ok: true, a: 1 };", "return { ...cfg };"),
        // not a whole returned object
        ("return { ...cfg, ok: true }.ok;", "return { ...cfg }.ok;"),
        ("const r = { ...cfg, ok: true };", "const r = { ...cfg };"),
        // a comment hides entries
        (
            "return { ...cfg, ok: true /* , x: 1 */ };",
            "return { ...cfg };",
        ),
        // a comment on its own entry would otherwise read as one field
        (
            "return { ...cfg, ok: true, // x\n };",
            "return { ...cfg, };",
        ),
        // an escape or quote inside the string is not read
        (r#"return { ...cfg, ok: "a\"b" };"#, "return { ...cfg };"),
        ("return { ...cfg, ok: 'it\\'s' };", "return { ...cfg };"),
        // `__proto__` sets the prototype, not a field
        ("return { ...cfg, __proto__: null };", "return { ...cfg };"),
        (
            "return { ...cfg, \"__proto__\": null };",
            "return { ...cfg };",
        ),
    ] {
        assert_eq!(SpreadOverride::read(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn an_input_that_already_carries_the_field_cannot_see_it() -> Result<(), String> {
    let change = SpreadOverride::read("return { ...cfg, ok: true };", "return { ...cfg };")
        .ok_or("expected a spread override")?;
    for (object, expected) in [
        (r#"{ name: "bo", ok: true }"#, OverrideInput::Carries),
        (r#"{ "ok": true, name }"#, OverrideInput::Carries),
        (r#"{ ok: false, ok: true }"#, OverrideInput::Carries),
        (r#"{ name: "bo", ok: false }"#, OverrideInput::Differs),
        (r#"{ name: "bo" }"#, OverrideInput::Differs),
        (r#"{ ok: true, ok: false }"#, OverrideInput::Differs),
        (r#"{ ok: flag }"#, OverrideInput::Unknown),
        (r#"{ ...base, name: "bo" }"#, OverrideInput::Unknown),
        (r#"{ ok }"#, OverrideInput::Unknown),
        (r#"{ ["o" + "k"]: false }"#, OverrideInput::Unknown),
        (r#"{ get ok() { return false; } }"#, OverrideInput::Unknown),
        (r#"{ ok: true /* real: false */ }"#, OverrideInput::Unknown),
        (r#"{ url: "http://x", ok: true }"#, OverrideInput::Carries),
        (r#"{ url: "http://x" }"#, OverrideInput::Differs),
        (r#"{ ok: "a\"b" }"#, OverrideInput::Unknown),
        (
            r#"{ name: "bo", arm: function () { this.ok = true; } }"#,
            OverrideInput::Unknown,
        ),
        (r#"{ name: "bo", arm: () => 1 }"#, OverrideInput::Unknown),
        (
            r#"{ name: "bo", arm: async function () { this.ok = true; } }"#,
            OverrideInput::Unknown,
        ),
        (
            r#"{ name: "bo", arm: async () => 1 }"#,
            OverrideInput::Unknown,
        ),
        (r#"{ name: "a=>b" }"#, OverrideInput::Differs),
        (r#"{ name: functional }"#, OverrideInput::Differs),
        (
            r#"{ name: "bo", arm() { this.ok = true; } }"#,
            OverrideInput::Unknown,
        ),
        ("cfg", OverrideInput::Unknown),
    ] {
        assert_eq!(change.input(object), expected, "{object}");
    }
    let number = SpreadOverride::read("return { ...o, n: 1 };", "return { ...o };")
        .ok_or("expected a spread override")?;
    assert_eq!(number.input("{ n: 1.0 }"), OverrideInput::Carries);
    assert_eq!(number.input("{ n: \"1\" }"), OverrideInput::Differs);
    let zero = SpreadOverride::read("return { ...o, n: 0 };", "return { ...o };")
        .ok_or("expected a spread override")?;
    assert_eq!(zero.input("{ n: -0 }"), OverrideInput::Differs);
    Ok(())
}

#[test]
fn an_owner_that_writes_or_passes_on_its_parameter_is_seen() {
    let written = |text: &str, any_call: bool| {
        ts_members_written(&ts_mask_literals_and_comments(text), "cfg", any_call)
    };
    for text in [
        "cfg.ok = false;",
        "cfg?.inner.ok += 1;",
        "cfg[\"ok\"] = false;",
        "cfg.count++;",
        "++cfg.count;",
        "cfg!.ok ??= true;",
        "delete cfg.ok;",
        "Object.assign(cfg, extra);",
        "Object.defineProperty(cfg, \"ok\", d);",
        "cfg.normalize();",
        "cfg.items.push(1);",
        "cfg.reset?.();",
        "[cfg.ok] = [false];",
        "for (cfg.key in source) {}",
        "for ([cfg.ok] of pairs) {}",
    ] {
        assert!(written(text, false), "{text}");
    }
    for text in [
        "return { ...cfg, ok: cfg.ok };",
        "if (cfg.ok === true) { return cfg.name; }",
        "const n = cfg.count + 1;",
        "log(\"cfg.ok = false\");",
        "other.cfg = 1;",
        "normalize(cfg);",
        "check({ ...cfg });",
    ] {
        assert!(!written(text, false), "{text}");
    }
    assert!(written("normalize(cfg);", true));
    assert!(written("normalize(a, cfg);", true));
    assert!(!written("check({ ...cfg });", true));
    assert!(!written("if (cfg) { return 1; }", true));
}

#[test]
fn reads_a_test_local_bound_once_to_an_object_literal() {
    let body = "const cfg = { name: \"bo\", ok: true };\n  expect(markOk(cfg)).toEqual(cfg);";
    assert_eq!(
        ts_test_local_object(body, "cfg", &["markOk"]).as_deref(),
        Some("{ name: \"bo\", ok: true }")
    );
    // The same body names another owner, so `markOk(cfg)` is a helper.
    assert_eq!(ts_test_local_object(body, "cfg", &["ready"]), None);
    assert_eq!(
        ts_test_local_object("const cfg: Settings = { ok: true };", "cfg", &["ready"]).as_deref(),
        Some("{ ok: true }")
    );
    assert_eq!(
        ts_test_local_object(
            "const cfg: Map<string, () => boolean> = { ok: true };",
            "cfg",
            &["ready"]
        )
        .as_deref(),
        Some("{ ok: true }")
    );
    for body in [
        "let cfg = { ok: true };",
        "const cfg = load();",
        "const cfg = { ok: true }; { const cfg = { ok: false }; }",
        "var cfg = { ok: true };",
        // a member written later, or the binding handed to a mutator
        "const cfg = { ok: true }; cfg.ok = false;",
        "const cfg = { ok: true }; cfg[\"ok\"] ||= false;",
        "const cfg = { ok: true }; delete cfg.ok;",
        "const cfg = { name: \"bo\", arm: setOk }; cfg.arm();",
        "const cfg = { ok: true }; cfg.list.push(1);",
        "const cfg = { ok: true }; cfg.arm?.();",
        "const cfg = { ok: true }; cfg.tag`x`;",
        "const cfg = { ok: true }; foo. expect(x).toEqual(cfg);",
        "const cfg = { ok: true }; [cfg.ok] = [false];",
        "const cfg = { ok: true }; ({ a: cfg.ok } = src);",
        "const cfg = { ok: true }; for (cfg.ok of flags) {}",
        "const cfg = { ok: false }; for ([cfg.ok] of [[true]]) {}",
        "const cfg = { ok: false }; for ({ a: cfg.ok } of rows) {}",
        "const cfg = { ok: true }; Object.assign(cfg, { ok: false });",
        // a callback parameter of the same name shadows the binding
        "const cfg = { ok: true }; [{}].forEach((cfg) => check(ready(cfg)));",
        "const cfg = { ok: true }; [{}].forEach(cfg => check(ready(cfg)));",
        "const cfg = { ok: true }; [{}].forEach(function (cfg) { check(ready(cfg)); });",
        "const cfg = { ok: true }; [{}].forEach(({ ...cfg }) => check(ready(cfg)));",
        "const cfg = { ok: true }; try { x(); } catch (cfg) { ready(cfg); }",
        // any use but a read or a whole owner or matcher argument
        "const cfg = { ok: true }; (cfg as any).ok = false;",
        "const cfg = { ok: true }; withOk(cfg);",
        "const cfg = { ok: true }; Reflect.set(cfg, \"ok\", false);",
        "const cfg = { ok: true }; const c = cfg; c.ok = false;",
        "const cfg = { ok: true }; if (cfg.ok == true) { log(cfg); }",
        "const cfg = { ok: true }; expect(ready([cfg][0])).toEqual(cfg);",
        // a method call on another value, or an optional call, is no matcher
        "const cfg = { ok: true }; new Defaults().apply(cfg);",
        "const cfg = { ok: true }; hooks.init?.(cfg);",
        "const cfg = { ok: true }; (x).fill(cfg);",
        "const cfg = { ok: true }; make().toFill(cfg);",
        // a qualified call of the owner's name on another receiver
        "const cfg = { ok: true }; legacy.ready(cfg);",
        // a commented-out declaration, or one in an inner block
        "// const cfg = { ok: true };\n expect(ready(cfg)).toEqual(cfg);",
        "expect(ready(cfg)).toEqual(cfg); { const cfg = { ok: true }; expect(cfg.ok).toBe(true); }",
        "{ const cfg = { ok: true }; } expect(ready(cfg)).toEqual(cfg);",
    ] {
        assert_eq!(
            ts_test_local_object(body, "cfg", &["ready"]),
            None,
            "{body}"
        );
    }
    assert_eq!(
        ts_test_local_object("const cfgs = { ok: true };", "cfg", &["ready"]),
        None
    );
    // Reading a member, a whole owner or matcher argument, a spread
    // copy, or a ternary after a call keeps the read.
    for body in [
        "const cfg = { ok: true }; expect(ready(cfg).ok).toBe(cfg.ok);",
        "const cfg = { ok: true }; const r = flag ? ready(cfg) : null;",
        "const cfg = { ok: true }; expect(ns.ready(cfg)).toEqual({ ...cfg, ok: true });",
        "const cfg = { ok: true }; expect(ready(cfg)).not.toBe(cfg);",
        "const cfg = { ok: true }; await expect(ready(cfg)).resolves.toEqual(cfg);",
        "test(\"t\", () => { const cfg = { ok: true }; expect(ready(cfg)).toEqual(cfg); });",
        "const cfg = { ok: true }; expect(await ready(cfg, 1)).toStrictEqual(cfg);",
    ] {
        assert_eq!(
            ts_test_local_object(body, "cfg", &["ready", "ns.ready"]).as_deref(),
            Some("{ ok: true }"),
            "{body}"
        );
    }
}
