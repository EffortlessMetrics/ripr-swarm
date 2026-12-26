//! A changed field of a literal passed to an unbound global call is not part
//! of the owner's return (#17554). Each case names the line of the property.

use super::call_argument_field::changed_field_is_call_argument;
use std::path::Path;

fn reads(source: &str, line: usize) -> bool {
    changed_field_is_call_argument(Path::new("src/a.ts"), source, line)
}

const FETCH: &str = "export async function load(slug: string) {
  const response = await fetch(`/api/${slug}`, {
    headers: { accept: \"text/plain\" },
  });
  return (await response.json()).text;
}
";

#[test]
fn a_field_of_a_fetch_options_literal_is_a_call_argument() {
    assert!(reads(FETCH, 3));
}

#[test]
fn a_line_without_a_property_is_not_read() {
    assert!(!reads(FETCH, 2));
    assert!(!reads(FETCH, 5));
    assert!(!reads(FETCH, 0));
    assert!(!reads(FETCH, 99));
}

#[test]
fn a_nested_array_of_objects_passed_to_a_global_is_a_call_argument() {
    let source = "export function send() {
  return navigator.sendBeacon(\"/x\", [
    { kind: \"a\" },
  ]);
}
";
    assert!(reads(source, 3));
}

#[test]
fn a_callee_the_file_binds_keeps_the_old_reading() {
    let declared = "function build(options: { mode: string }) {
  return options.mode;
}
export function label() {
  return build({
    mode: \"slow\",
  });
}
";
    assert!(!reads(declared, 6));
    let imported = "import { merge } from \"lodash\";
export function settings() {
  return merge({}, {
    mode: \"slow\",
  });
}
";
    assert!(!reads(imported, 4));
    let parameter = "export function post(client: { send(o: object): string }) {
  return client.send({
    mode: \"slow\",
  });
}
";
    assert!(!reads(parameter, 3));
}

#[test]
fn a_global_outside_the_effect_list_keeps_the_old_reading() {
    for source in [
        "export function money(n: number) {\n  return new Intl.NumberFormat(\"en\", {\n    style: \"currency\",\n  }).format(n);\n}\n",
        "export function bytes() {\n  return Buffer.from(JSON.stringify({\n    mode: \"slow\",\n  }));\n}\n",
        "export function custom() {\n  return someGlobalBuilder({\n    mode: \"slow\",\n  });\n}\n",
    ] {
        assert!(!reads(source, 3), "{source}");
    }
}

#[test]
fn a_value_building_global_keeps_the_old_reading() {
    let source = "export function encode() {
  return JSON.stringify({
    mode: \"slow\",
  });
}
";
    assert!(!reads(source, 3));
}

#[test]
fn a_literal_bound_returned_or_inside_a_callback_is_not_a_call_argument() {
    let bound = "export function options() {
  const value = {
    mode: \"slow\",
  };
  return value;
}
";
    assert!(!reads(bound, 3));
    let returned = "export function options() {
  return {
    mode: \"slow\",
  };
}
";
    assert!(!reads(returned, 3));
    let callback = "export function run() {
  return fetch(\"/x\").then(() => ({
    mode: \"slow\",
  }));
}
";
    assert!(!reads(callback, 3));
}

#[test]
fn an_unparsable_source_is_not_read() {
    assert!(!reads("export function (", 1));
}

#[test]
fn a_called_with_payload_spelling_the_new_property_observes_the_argument() {
    use super::call_argument_field::payload_spells_changed_property as spells;
    let old = "    headers: { accept: \"text/plain\" },";
    let new = "    headers: { accept: \"application/json\" }, // json now";
    // The exact argument, with other spacing and quotes.
    assert!(spells(
        old,
        new,
        "\"/api/a\", {headers: {accept: 'application/json'}}"
    ));
    // `expect.anything()` is not a literal payload; an argument that names
    // the old value, another value or only the key does not observe it.
    // A sibling key whose text ends with the changed property.
    assert!(!spells("    id: 1,", "    id: 2,", "{ valid: 2 }"));
    assert!(spells(
        "    id: 1,",
        "    id: 2,",
        "\"/api\", { valid: 1, id: 2 }"
    ));
    for payload in [
        "\"/api/a\", { headers: { accept: \"text/plain\" } }",
        "\"/api/a\", { headers: { accept: \"text/html\" } }",
        "\"/api/a\", { headers: {} }",
        "\"application/json\"",
    ] {
        assert!(!spells(old, new, payload), "{payload}");
    }
    // A line that is not one `key: value` property, or an unchanged one.
    assert!(!spells("  });", "  }, 1);", "{ headers: 1 }"));
    assert!(!spells(
        new,
        new,
        "{ headers: { accept: \"application/json\" } }"
    ));
}

#[test]
fn a_literal_called_with_in_a_test_body_observes_the_argument() {
    use super::call_argument_field::called_with_spells_changed_property as observes;
    let old = "    headers: { accept: \"text/plain\" },";
    let new = "    headers: { accept: \"application/json\" },";
    let body = |assertion: &str| {
        format!(
            "const fetchMock = vi.fn();\nvi.stubGlobal(\"fetch\", fetchMock);\nexpect(await loadText(\"a\")).toBe(\"hi\");\n{assertion}\n"
        )
    };
    // A nested literal payload across lines, and the last-call matcher.
    assert!(observes(
        &body(
            "expect(fetchMock).toHaveBeenCalledWith(\"/api/a\", {\n  headers: { accept: \"application/json\" },\n});"
        ),
        "fetch",
        old,
        new
    ));
    assert!(observes(
        &body(
            "expect(fetchMock).toHaveBeenLastCalledWith(`/api/a`, { headers: { accept: 'application/json' } });"
        ),
        "fetch",
        old,
        new
    ));
    for assertion in [
        // A non-literal argument, a negated matcher, the old value, no payload.
        "expect(fetchMock).toHaveBeenCalledWith(\"/api/a\", expect.anything());",
        "expect(fetchMock).toHaveBeenCalledWith(url, { headers: { accept: \"application/json\" } });",
        "expect(fetchMock).not.toHaveBeenCalledWith(\"/api/a\", { headers: { accept: \"application/json\" } });",
        "expect(fetchMock).toHaveBeenCalledWith(\"/api/a\", { headers: { accept: \"text/plain\" } });",
        "expect(fetchMock).toHaveBeenCalled();",
        "expect(fetchMock).toHaveBeenCalledWith(\"/api/a\", { headers: { accept: \"application/json\" }",
    ] {
        assert!(
            !observes(&body(assertion), "fetch", old, new),
            "{assertion}"
        );
    }
}

#[test]
fn a_called_with_on_another_mock_or_a_sibling_key_does_not_observe_the_argument() {
    use super::call_argument_field::called_with_spells_changed_property as observes;
    let (old, new) = ("    id: 1,", "    id: 2,");
    let assertion = "expect(fetchMock).toHaveBeenCalledWith(\"/api\", { id: 2 });";
    let stubbed = |rest: &str| {
        format!("const fetchMock = vi.fn();\nvi.stubGlobal(\"fetch\", fetchMock);\n{rest}\n")
    };
    // The callee's own mock with the exact property observes it.
    assert!(observes(&stubbed(assertion), "fetch", old, new));
    for (label, body) in [
        // #17659 review: `valid: 2` ends with the text `id: 2`, and `audit` is
        // not the mock that receives the changed object.
        (
            "sibling-key-other-mock",
            stubbed("expect(audit).toHaveBeenCalledWith({ valid: 2 });"),
        ),
        (
            "sibling-key-callee-mock",
            stubbed("expect(fetchMock).toHaveBeenCalledWith(\"/api\", { valid: 2 });"),
        ),
        (
            "exact-property-other-mock",
            stubbed("expect(audit).toHaveBeenCalledWith({ id: 2 });"),
        ),
        (
            "unbound-name",
            format!("{assertion}\n"),
        ),
        (
            "stubbed-other-global",
            "const fetchMock = vi.fn();\nvi.stubGlobal(\"WebSocket\", fetchMock);\nexpect(fetchMock).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string(),
        ),
    ] {
        assert!(!observes(&body, "fetch", old, new), "{label}");
    }
    for (label, body) in [
        ("bare-global", "expect(fetch).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string()),
        (
            "global-prefix",
            "expect(globalThis.fetch).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string(),
        ),
        (
            "mocked",
            "expect(vi.mocked(fetch)).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string(),
        ),
        (
            "assigned",
            "const fetchMock = jest.fn();\nglobal.fetch = fetchMock;\nexpect(fetchMock).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string(),
        ),
        (
            "spied",
            "const spy = jest.spyOn(global, 'fetch');\nexpect(spy).toHaveBeenCalledWith(\"/api\", { id: 2 });\n".to_string(),
        ),
    ] {
        assert!(observes(&body, "fetch", old, new), "{label}");
    }
    // A member callee: `console.log` spied through its object.
    assert!(observes(
        "const log = vi.spyOn(console, \"log\");\nexpect(log).toHaveBeenCalledWith({ id: 2 });\n",
        "console.log",
        old,
        new
    ));
    assert!(!observes(
        "const log = vi.spyOn(console, \"warn\");\nexpect(log).toHaveBeenCalledWith({ id: 2 });\n",
        "console.log",
        old,
        new
    ));
}

#[test]
fn a_rebound_or_shadowed_mock_name_does_not_observe_the_argument() {
    // #17659 review: the same assertion and payload, with and without a
    // later reassignment or a shadowing binding of the spy name.
    use super::call_argument_field::called_with_spells_changed_property as observes;
    let (old, new) = ("    id: 1,", "    id: 2,");
    let assertion = "expect(spy).toHaveBeenCalledWith({ id: 2 });";
    let bound = format!("let spy = vi.spyOn(console, \"log\");\n{assertion}\n");
    assert!(observes(&bound, "console.log", old, new));
    let declared_then_assigned =
        format!("let spy;\nspy = vi.spyOn(console, \"log\");\n{assertion}\n");
    assert!(observes(&declared_then_assigned, "console.log", old, new));
    for (label, body) in [
        (
            "reassigned",
            format!(
                "let spy = vi.spyOn(console, \"log\");\nspy = vi.spyOn(console, \"warn\");\n{assertion}\n"
            ),
        ),
        (
            "compound-write",
            format!("let spy = vi.spyOn(console, \"log\");\nspy ??= other;\n{assertion}\n"),
        ),
        (
            "inner-block-shadow",
            format!(
                "const spy = vi.spyOn(console, \"log\");\n{{\n  const spy = vi.spyOn(console, \"warn\");\n  {assertion}\n}}\n"
            ),
        ),
        (
            "arrow-parameter",
            format!(
                "const spy = vi.spyOn(console, \"log\");\n[other].forEach((spy) => {{\n  {assertion}\n}});\n"
            ),
        ),
        (
            "bare-arrow-parameter",
            format!(
                "const spy = vi.spyOn(console, \"log\");\n[other].forEach(spy => {assertion});\n"
            ),
        ),
        (
            "destructured",
            format!(
                "const spy = vi.spyOn(console, \"log\");\n{{\n  const {{ spy }} = mocks;\n  {assertion}\n}}\n"
            ),
        ),
        (
            "function-parameter",
            format!(
                "const spy = vi.spyOn(console, \"log\");\nfunction check(spy) {{\n  {assertion}\n}}\ncheck(other);\n"
            ),
        ),
    ] {
        assert!(!observes(&body, "console.log", old, new), "{label}");
    }
    // The stubbed-global form: reassigning the stub's name after the stub.
    let stub = "const fetchMock = vi.fn();\nvi.stubGlobal(\"fetch\", fetchMock);\n";
    let fetch_assertion = "expect(fetchMock).toHaveBeenCalledWith(\"/api\", { id: 2 });\n";
    assert!(observes(
        &format!("{stub}{fetch_assertion}"),
        "fetch",
        old,
        new
    ));
    assert!(!observes(
        &format!(
            "let fetchMock = vi.fn();\nvi.stubGlobal(\"fetch\", fetchMock);\nfetchMock = vi.fn();\n{fetch_assertion}"
        ),
        "fetch",
        old,
        new
    ));
}

#[test]
fn an_effect_global_name_the_file_binds_keeps_the_old_reading() {
    // `fetch` is on the effect list, so only the bound-name check keeps these.
    let declared = "function fetch(u: string, o: { h: string }) {
  return o.h;
}
export function header() {
  return fetch(\"/x\", {
    h: \"a\",
  });
}
";
    assert!(!reads(declared, 6));
    let imported = "import fetch from \"node-fetch\";
export function header() {
  return fetch(\"/x\", {
    h: \"a\",
  });
}
";
    assert!(!reads(imported, 4));
    let destructured = "export function header(deps: { fetch: (u: string, o: object) => string }) {
  const { fetch } = deps;
  return fetch(\"/x\", {
    h: \"a\",
  });
}
";
    assert!(!reads(destructured, 4));
    // The same shape with the global `fetch` is read as a call argument.
    let global = "export function header() {
  return fetch(\"/x\", {
    h: \"a\",
  });
}
";
    assert!(reads(global, 3));
}

#[test]
fn a_timer_argument_keeps_the_old_reading() {
    // A timer forwards extra arguments to its callback, which can return them.
    let source = "export function later() {
  return new Promise((resolve) => setTimeout(resolve, 0, {
    value: 1,
  }));
}
";
    assert!(!reads(source, 3));
}

#[test]
fn a_line_whose_properties_disagree_keeps_the_old_reading() {
    let source = "export function load(u: string, h: string) {
  return fetch(u, { h }).then((r) => ({ ...r, mode: \"x\" }));
}
";
    assert!(!reads(source, 2));
}

#[test]
fn the_call_argument_reading_names_the_effect_global_callee() {
    use super::call_argument_field::changed_field_call_callee as callee;
    let path = Path::new("src/a.ts");
    assert_eq!(callee(path, FETCH, 3).as_deref(), Some("fetch"));
    let logged = "export function note(id: number) {
  console.log({
    id: id,
  });
  return id;
}
";
    assert_eq!(callee(path, logged, 3).as_deref(), Some("console.log"));
    assert_eq!(callee(path, logged, 1), None);
}
