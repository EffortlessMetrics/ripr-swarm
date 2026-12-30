//! Getter owners reached through an exported factory (#10402, colinhacks/zod):
//! a test that binds `const box = cached(...)` and reads `box.value` ran the
//! getter of the class the factory returned, but the getter was reported
//! `no_static_path` because reach was keyed on a call of the owner name. The
//! relation lends reach and the assertion's oracle and the classifier decides
//! the class as for a constructed receiver; every shape that could make the
//! receiver or the getter something else records no reach.

use super::*;

const CHANGED: &str = "    if (getter !== undefined) {";

const CACHE: &str = "export class Cached<T> {\n  private _getter: (() => T) | undefined;\n  private _value: T | undefined;\n\n  constructor(getter: () => T) {\n    this._getter = getter;\n  }\n\n  get value(): T {\n    const getter = this._getter;\n    if (getter !== undefined) {\n      this._value = getter();\n      this._getter = undefined;\n    }\n    return this._value as T;\n  }\n}\n\nexport function cached<T>(getter: () => T): Cached<T> {\n  return new Cached(getter);\n}\n";

const READ_TEST: &str = "import { cached } from '../src/cache';\n\ntest('memoizes', () => {\n  let runs = 0;\n  const box = cached(() => ++runs);\n  expect(runs).toBe(0);\n  expect(box.value).toBe(1);\n  expect(box.value).toBe(1);\n  expect(runs).toBe(1);\n});\n";

fn getter_finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    getter_finding_at(label, owner_source, test_source, CHANGED)
}

fn getter_finding_at(
    label: &str,
    owner_source: &str,
    test_source: &str,
    changed: &str,
) -> Result<Finding, String> {
    let line = owner_source
        .lines()
        .position(|line| line == changed)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cache.ts"), owner_source)?;
    ts_write_file(&root.join("tests/cache.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cache.ts", &[(line, changed)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::value"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for the `value` getter"))
}

fn assert_related(label: &str, owner_source: &str, test_source: &str) -> Result<(), String> {
    let finding = getter_finding(label, owner_source, test_source)?;
    assert!(
        !finding.related_tests.is_empty(),
        "{label}: the test reads the getter of a factory-built instance"
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    // The changed predicate boundary is not discriminated by this test, so the
    // finding stays below `exposed`. The class for other changed lines is the
    // classifier's, exactly as for a constructed receiver (see
    // `factory_receiver_classifies_like_a_constructed_receiver`).
    assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    assert_ne!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

fn assert_no_static_path(label: &str, owner_source: &str, test_source: &str) -> Result<(), String> {
    let finding = getter_finding(label, owner_source, test_source)?;
    assert!(
        finding.related_tests.is_empty(),
        "{label}: no reach is established, related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

fn factory_entry_names(owner_source: &str) -> Vec<String> {
    extract_owners(Path::new("src/cache.ts"), owner_source)
        .into_iter()
        .find(|candidate| candidate.name == "value")
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .filter(|entry| entry.instance_factory)
                .map(|entry| entry.name)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn getter_read_on_a_factory_built_receiver_relates() -> Result<(), String> {
    assert_eq!(factory_entry_names(CACHE), ["cached"]);
    assert_related("factory-read", CACHE, READ_TEST)
}

#[test]
fn namespace_import_factory_call_relates() -> Result<(), String> {
    let test = READ_TEST
        .replace("import { cached }", "import * as util")
        .replace("= cached(", "= util.cached(");
    assert_related("factory-namespace", CACHE, &test)
}

#[test]
fn renamed_import_factory_call_relates() -> Result<(), String> {
    let test = READ_TEST
        .replace("{ cached }", "{ cached as memo }")
        .replace("= cached(", "= memo(");
    assert_related("factory-renamed", CACHE, &test)
}

#[test]
fn arrow_const_factory_and_export_list_relate() -> Result<(), String> {
    let source = CACHE.replace(
        "export function cached<T>(getter: () => T): Cached<T> {\n  return new Cached(getter);\n}\n",
        "const make = <T>(getter: () => T) => new Cached(getter);\nexport { make as cached };\n",
    );
    assert_eq!(factory_entry_names(&source), ["cached"]);
    assert_related("factory-arrow", &source, READ_TEST)
}

#[test]
fn factory_without_a_getter_read_is_no_static_path() -> Result<(), String> {
    let test = "import { cached } from '../src/cache';\n\ntest('runs', () => {\n  let runs = 0;\n  const box = cached(() => ++runs);\n  expect(box).toBeDefined();\n});\n";
    assert_no_static_path("factory-no-read", CACHE, test)
}

#[test]
fn getter_read_on_an_unrelated_receiver_is_no_static_path() -> Result<(), String> {
    let test = "import { cached } from '../src/cache';\n\ntest('other', () => {\n  const box = { value: 1 };\n  const unused = cached(() => 2);\n  expect(box.value).toBe(1);\n});\n";
    assert_no_static_path("unrelated-receiver", CACHE, test)
}

#[test]
fn rebound_receiver_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "const box = cached(() => ++runs);",
        "let box = cached(() => ++runs);\n  box = { value: 1 } as never;",
    );
    assert_no_static_path("rebound-receiver", CACHE, &test)
}

#[test]
fn redeclared_receiver_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "  expect(runs).toBe(0);",
        "  {\n    const box = { value: 1 };\n    expect(box.value).toBe(1);\n  }",
    );
    assert_no_static_path("redeclared-receiver", CACHE, &test)
}

#[test]
fn result_of_the_factory_call_is_not_the_receiver() -> Result<(), String> {
    let test = READ_TEST.replace("cached(() => ++runs);", "cached(() => ++runs).value;");
    assert_no_static_path("chained-read", CACHE, &test)
}

#[test]
fn computed_access_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace("box.value", "box['value']");
    assert_no_static_path("computed-access", CACHE, &test)
}

#[test]
fn getter_spy_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "  expect(runs).toBe(0);",
        "  vi.spyOn(box, 'value', 'get').mockReturnValue(1);",
    );
    assert_no_static_path("getter-spy", CACHE, &test)
}

#[test]
fn defined_property_on_the_receiver_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "  expect(runs).toBe(0);",
        "  Object.defineProperty(box, 'value', { value: 1 });",
    );
    assert_no_static_path("define-property", CACHE, &test)
}

#[test]
fn mocked_owner_module_is_no_static_path() -> Result<(), String> {
    let test = format!("vi.mock('../src/cache');\n{READ_TEST}");
    assert_no_static_path("mocked-module", CACHE, &test)
}

#[test]
fn mocked_factory_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "  let runs = 0;",
        "  vi.spyOn(cacheModule, 'cached').mockReturnValue({ value: 1 } as never);\n  let runs = 0;",
    );
    let test = format!("import * as cacheModule from '../src/cache';\n{test}");
    assert_no_static_path("mocked-factory", CACHE, &test)
}

#[test]
fn shadowed_factory_name_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace(
        "  let runs = 0;",
        "  const cached = (getter: () => number) => ({ value: getter() });\n  let runs = 0;",
    );
    assert_no_static_path("shadowed-factory", CACHE, &test)
}

#[test]
fn factory_from_an_unrelated_module_is_no_static_path() -> Result<(), String> {
    let test = READ_TEST.replace("'../src/cache'", "'../src/other'");
    assert_no_static_path("unrelated-module", CACHE, &test)
}

#[test]
fn factories_that_may_build_something_else_record_no_entry() {
    let subclass = CACHE.replace("  return new Cached(getter);", "  return new Sub(getter);")
        + "class Sub<T> extends Cached<T> {\n  get value(): T {\n    return undefined as T;\n  }\n}\n";
    assert!(factory_entry_names(&subclass).is_empty(), "other class");
    let conditional = CACHE.replace(
        "  return new Cached(getter);",
        "  if (getter.length > 0) {\n    return new Cached(getter);\n  }\n  return { value: 1 } as never;",
    );
    assert!(
        factory_entry_names(&conditional).is_empty(),
        "mixed returns"
    );
    let falls_through = CACHE.replace(
        "  return new Cached(getter);",
        "  if (getter.length > 0) {\n    return new Cached(getter);\n  }",
    );
    assert!(
        factory_entry_names(&falls_through).is_empty(),
        "no final return"
    );
    let asynchronous = CACHE.replace("export function cached", "export async function cached");
    assert!(factory_entry_names(&asynchronous).is_empty(), "async");
    let shadowed_class = CACHE.replace(
        "  return new Cached(getter);",
        "  const Cached = class {};\n  return new Cached(getter);",
    );
    assert!(
        factory_entry_names(&shadowed_class).is_empty(),
        "shadowed class"
    );
    let param_class = CACHE.replace("(getter: () => T)", "(getter: () => T, Cached = Object)");
    assert!(factory_entry_names(&param_class).is_empty(), "param class");
    let reassigned = format!("{CACHE}cached = undefined as never;\n");
    assert!(factory_entry_names(&reassigned).is_empty(), "reassigned");
    let duplicate = format!("{CACHE}export const cached = 1;\n");
    assert!(factory_entry_names(&duplicate).is_empty(), "duplicate");
    let unexported = CACHE.replace("export function cached", "function cached");
    assert!(factory_entry_names(&unexported).is_empty(), "not exported");
}

#[test]
fn classes_that_can_replace_the_getter_record_no_entry() {
    let field = CACHE.replace(
        "  private _value: T | undefined;",
        "  private _value: T | undefined;\n  value = 1;",
    );
    assert!(factory_entry_names(&field).is_empty(), "instance field");
    let assigned = CACHE.replace(
        "    this._getter = getter;\n  }",
        "    this._getter = getter;\n    this.value = 1;\n  }",
    );
    assert!(factory_entry_names(&assigned).is_empty(), "this assignment");
    let prototype = format!("{CACHE}Cached.prototype.extra = 1;\n");
    assert!(factory_entry_names(&prototype).is_empty(), "prototype edit");
    let define =
        format!("{CACHE}Object.defineProperty(Cached.prototype, 'value', {{ value: 1 }});\n");
    assert!(factory_entry_names(&define).is_empty(), "defineProperty");
    let repeated =
        format!("{CACHE}function scope() {{\n  class Cached {{}}\n  return Cached;\n}}\n");
    assert!(factory_entry_names(&repeated).is_empty(), "repeated class");
}

/// Static factories fill only the slots exported factories leave: a class
/// with a full set of statics keeps the exported factory a test relates
/// through.
#[test]
fn exported_factory_keeps_its_slot_beside_a_full_set_of_static_factories() -> Result<(), String> {
    let statics: String = (0..16)
        .map(|index| {
            format!("  static a{index:02}(): Cached<number> {{ return new Cached(() => 1); }}\n")
        })
        .collect();
    let owner = CACHE.replace(
        "  get value(): T {",
        &format!("{statics}  get value(): T {{"),
    );
    let names = factory_entry_names(&owner);
    assert_eq!(names.len(), 16, "bounded: {names:?}");
    assert!(names.iter().any(|name| name == "cached"), "{names:?}");
    assert_eq!(
        names.iter().filter(|name| name.starts_with('a')).count(),
        15,
        "statics fill the rest: {names:?}"
    );
    assert_related("mixed-kind-limit", &owner, READ_TEST)
}

#[test]
fn only_getters_and_ordinary_methods_record_a_factory_entry() {
    // An ordinary method is called on a factory-built receiver as a getter
    // is read on one (#15924).
    let method = CACHE.replace("get value(): T", "value(): T");
    assert_eq!(factory_entry_names(&method), ["cached"]);
    // The negative rows must still extract the owner they speak about.
    let has_value_owner = |source: &str| {
        extract_owners(Path::new("src/cache.ts"), source)
            .iter()
            .any(|owner| owner.name == "value")
    };
    let setter = CACHE.replace("get value(): T", "set value(next: T)");
    assert!(has_value_owner(&setter), "setter owner");
    assert!(factory_entry_names(&setter).is_empty(), "setter");
    let static_method = CACHE.replace("get value(): T", "static value(): T");
    assert!(has_value_owner(&static_method), "static owner");
    assert!(factory_entry_names(&static_method).is_empty(), "static");
}

#[test]
fn factory_receiver_classifies_like_a_constructed_receiver() -> Result<(), String> {
    // The relation lends reach and the assertion's oracle; the classifier then
    // decides the class as for `new Cached(...)`, whatever line changed.
    let returned = "    return this._value as T;";
    let direct = READ_TEST
        .replace("import { cached }", "import { Cached }")
        .replace("= cached(", "= new Cached(");
    let through_factory = getter_finding_at("parity-factory", CACHE, READ_TEST, returned)?;
    let constructed = getter_finding_at("parity-new", CACHE, &direct, returned)?;
    assert!(!through_factory.related_tests.is_empty());
    assert_eq!(through_factory.class, constructed.class);
    assert_eq!(through_factory.ripr.reach.state, StageState::Yes);
    Ok(())
}

fn with_namespace_import(test: &str) -> String {
    test.replace("import { cached }", "import * as m")
        .replace("= cached(", "= m.cached(")
}

#[test]
fn once_variants_and_mocked_wrappers_on_the_factory_are_no_static_path() -> Result<(), String> {
    for (label, spy) in [
        (
            "return-once",
            "vi.spyOn(m, 'cached').mockReturnValueOnce({ value: 1 } as never);",
        ),
        (
            "implementation-once",
            "vi.spyOn(m, 'cached').mockImplementationOnce(() => ({ value: 1 }) as never);",
        ),
        ("call-through-spy", "vi.spyOn(m, \"cached\");"),
        (
            "mocked-wrapper",
            "vi.mocked(m.cached).mockReturnValueOnce({ value: 1 } as never);",
        ),
        ("assigned", "m.cached = (() => ({ value: 1 })) as never;"),
    ] {
        let test = with_namespace_import(READ_TEST)
            .replace("  let runs = 0;", &format!("  {spy}\n  let runs = 0;"));
        assert_no_static_path(label, CACHE, &test)?;
    }
    Ok(())
}

#[test]
fn receiver_identity_shapes_are_no_static_path() -> Result<(), String> {
    let imports = "import { cached } from '../src/cache';\n\n";
    for (label, body, prelude) in [
        (
            "block-scope-leak",
            "  {\n    const box = cached(() => 1);\n    expect(box).toBeDefined();\n  }\n  expect(box.value).toBe(1);",
            "const box = { value: 1 };\n",
        ),
        (
            "catch-parameter",
            "  const box = cached(() => 1);\n  try {\n    throw new Error('x');\n  } catch (box) {\n    expect(box.value).toBe(1);\n  }",
            "",
        ),
        (
            "arrow-parameter",
            "  const box = cached(() => 1);\n  [{ value: 1 }].forEach((box) => {\n    expect(box.value).toBe(1);\n  });",
            "",
        ),
        (
            "function-parameter",
            "  const box = cached(() => 1);\n  function check(box: { value: number }) {\n    expect(box.value).toBe(1);\n  }\n  check({ value: 1 });",
            "",
        ),
        (
            "oracle-on-another-object",
            "  const box = cached(() => 1);\n  void box.value;\n  const other = { value: 1 };\n  expect(other.value).toBe(1);",
            "",
        ),
        (
            "read-outside-expect",
            "  const box = cached(() => 1);\n  const seen = box.value;\n  expect(seen).toBe(1);",
            "",
        ),
    ] {
        let test = format!("{imports}{prelude}test('t', () => {{\n{body}\n}});\n");
        assert_no_static_path(label, CACHE, &test)?;
    }
    Ok(())
}

#[test]
fn file_level_replacements_are_no_static_path() -> Result<(), String> {
    for (label, prelude) in [
        (
            "top-level-define-property",
            "Object.defineProperty(Cached.prototype, 'value', { get: () => 1 });\n",
        ),
        (
            "before-each-getter-spy",
            "beforeEach(() => {\n  vi.spyOn(Cached.prototype, 'value', 'get').mockReturnValue(1);\n});\n",
        ),
        ("proto-write", "const base = { __proto__: null };\n"),
        ("prototype-assignment", "Cached.prototype.value = 1;\n"),
        (
            "top-level-factory-spy",
            "vi.spyOn(cacheModule, 'cached').mockReturnValueOnce({ value: 1 } as never);\n",
        ),
    ] {
        let test = format!("{prelude}{READ_TEST}");
        assert_no_static_path(label, CACHE, &test)?;
    }
    Ok(())
}

#[test]
fn classes_with_other_instance_sources_record_no_entry() {
    let returns_object = CACHE.replace(
        "    this._getter = getter;\n  }",
        "    this._getter = getter;\n    return {} as never;\n  }",
    );
    assert!(
        factory_entry_names(&returns_object).is_empty(),
        "constructor return"
    );
    let imported_base = format!(
        "import {{ Base }} from './base';\n{}",
        CACHE.replace(
            "export class Cached<T> {",
            "export class Cached<T> extends Base {"
        )
    );
    assert!(
        factory_entry_names(&imported_base).is_empty(),
        "imported base"
    );
    let call_base = CACHE.replace(
        "export class Cached<T> {",
        "export class Cached<T> extends mixin(Object) {",
    );
    assert!(factory_entry_names(&call_base).is_empty(), "call base");
    let clean_base = format!(
        "class Base {{}}\n{}",
        CACHE.replace(
            "export class Cached<T> {",
            "export class Cached<T> extends Base {"
        )
    );
    assert_eq!(factory_entry_names(&clean_base), ["cached"], "clean base");
    let base_field = format!(
        "class Base {{\n  value = 1;\n}}\n{}",
        CACHE.replace(
            "export class Cached<T> {",
            "export class Cached<T> extends Base {"
        )
    );
    assert!(factory_entry_names(&base_field).is_empty(), "base field");
    let base_returns = format!(
        "class Base {{\n  constructor() {{\n    return {{}};\n  }}\n}}\n{}",
        CACHE.replace(
            "export class Cached<T> {",
            "export class Cached<T> extends Base {"
        )
    );
    assert!(
        factory_entry_names(&base_returns).is_empty(),
        "base constructor return"
    );
    let reassigned_class = format!("{CACHE}Cached = class {{}} as never;\n");
    assert!(
        factory_entry_names(&reassigned_class).is_empty(),
        "class name reassigned"
    );
    let duplicate_getter = CACHE.replace(
        "  get value(): T {",
        "  get value(): T {\n    return this._value as T;\n  }\n\n  get value(): T {",
    );
    assert!(
        factory_entry_names(&duplicate_getter).is_empty(),
        "duplicate getter"
    );
    let proto = format!("{CACHE}const shape = {{ __proto__: null }};\n");
    assert!(factory_entry_names(&proto).is_empty(), "__proto__");
}

fn inject_after_receiver(snippet: &str) -> String {
    READ_TEST.replace("  expect(runs).toBe(0);", &format!("  {snippet}"))
}

#[test]
fn closed_rule_refuses_indirection_shapes() -> Result<(), String> {
    for (label, snippet) in [
        (
            "define-properties",
            "Object.defineProperties(box, { value: { get: () => 1 } });",
        ),
        (
            "reflect-define",
            "Reflect.defineProperty(box, 'value', { get: () => 1 });",
        ),
        (
            "variable-key-spy",
            "const k = 'value';\n  vi.spyOn(Object.getPrototypeOf(box), k, 'get').mockReturnValue(1);",
        ),
        (
            "spaced-define",
            "Object.defineProperty (box, 'value', { get: () => 1 });",
        ),
        ("newline-spy", "vi.spyOn\n(box, 'value', 'get');"),
        (
            "aliased-spy",
            "const s = vi.spyOn;\n  s(box, 'value', 'get');",
        ),
        ("computed-assignment", "(box as any)['val' + 'ue'] = 1;"),
        ("set-prototype", "Object.setPrototypeOf(box, {});"),
        ("cast-rebind", "(box as any) = { value: 1 };"),
        ("non-null-rebind", "box! = { value: 1 };"),
        (
            "parenthesized-conditional-rebind",
            "if (runs === 0) (box) = { value: 1 };",
        ),
        (
            "sinon-getter-stub",
            "sinon.stub(Cached.prototype, 'value').get(() => 1);",
        ),
        (
            "sinon-replace-getter",
            "sinon.replaceGetter(obj, 'value', () => 1);",
        ),
        (
            "sinon-namespace-stub",
            "sinon.stub(ns, 'cached').returns(box);",
        ),
        ("td-replace", "td.replace('../src/cache');"),
        ("proxyquire", "const m = proxyquire('../src/cache', {});"),
        ("rewire", "const m = rewire('../src/cache');"),
        (
            "stub-instance",
            "const s = sinon.createStubInstance(Cached);",
        ),
        (
            "mocked-computed",
            "vi.mocked(m['ca' + 'ched']).mockReturnValueOnce({ value: 1 } as never);",
        ),
    ] {
        let test = inject_after_receiver(snippet);
        assert_no_static_path(label, CACHE, &test)?;
    }
    for (label, prelude) in [
        (
            "helper-tamper",
            "function tamper(o: object, k: string, d: PropertyDescriptor) {\n  Object.defineProperty(o, k, d);\n}\n",
        ),
        (
            "replace-property",
            "jest.replaceProperty(globalThis, 'x', 1);\n",
        ),
    ] {
        let test = format!("{prelude}{READ_TEST}");
        assert_no_static_path(label, CACHE, &test)?;
    }
    Ok(())
}

#[test]
fn oversized_argument_lists_refuse() -> Result<(), String> {
    let prelude = format!(
        "vi.mock('../src/other', () => ({{ pad: '{}' }}));\n",
        "x".repeat(9000)
    );
    let test = format!("{prelude}{READ_TEST}");
    assert_no_static_path("oversized-arguments", CACHE, &test)
}

#[test]
fn method_parameters_shadow_the_receiver() -> Result<(), String> {
    for (label, body) in [
        (
            "object-method",
            "  const box = cached(() => 1);\n  const h = {\n    m(box: { value: number }) {\n      expect(box.value).toBe(1);\n    },\n  };\n  h.m({ value: 1 });",
        ),
        (
            "object-method-paren-return",
            "  const box = cached(() => 1);\n  const o = {\n    m(box: any): () => number {\n      expect(box.value).toBe(1);\n      return () => 1;\n    },\n  };\n  o.m({ value: 1 });",
        ),
        (
            "class-method-paren-return",
            "  const box = cached(() => 1);\n  class H {\n    m(box: any): () => number {\n      expect(box.value).toBe(1);\n      return () => 1;\n    }\n  }\n  new H().m({ value: 1 });",
        ),
        (
            "class-method",
            "  const box = cached(() => 1);\n  class H {\n    run(box: { value: number }): void {\n      expect(box.value).toBe(1);\n    }\n  }\n  new H().run({ value: 1 });",
        ),
    ] {
        let test = format!(
            "import {{ cached }} from '../src/cache';\n\ntest('t', () => {{\n{body}\n}});\n"
        );
        assert_no_static_path(label, CACHE, &test)?;
    }
    Ok(())
}

#[test]
fn ordinary_spies_and_destructuring_do_not_over_refuse() -> Result<(), String> {
    let test = format!("vi.spyOn(console, 'log');\n{READ_TEST}").replace(
        "  expect(runs).toBe(0);",
        "  const [first] = [1];\n  expect(first).toBe(1);",
    );
    assert_related("ordinary-spy-and-destructuring", CACHE, &test)
}

#[test]
fn owner_side_casts_and_decorators_record_no_entry() {
    for (label, extra) in [
        (
            "static-block-key",
            "static { const k = 'value'; Object.defineProperty(this.prototype, k, { get: () => 1 }); }",
        ),
        (
            "reflect-define",
            "Reflect.defineProperty(Cached.prototype, 'value', {});",
        ),
        (
            "spaced-define",
            "Object.defineProperty (Cached.prototype, 'value', {});",
        ),
        (
            "spaced-define-many",
            "Object.defineProperties (Cached.prototype, {});",
        ),
        (
            "module-level-variable-key",
            "const k = 'value';\nObject.defineProperty(Object.getPrototypeOf(cached(() => 1)), k, {});",
        ),
    ] {
        let owner = format!("{CACHE}{extra}\n");
        assert!(factory_entry_names(&owner).is_empty(), "{label}");
    }
    let class_cast = format!("{CACHE}(Cached as any) = null;\n");
    assert!(factory_entry_names(&class_cast).is_empty(), "class cast");
    let factory_cast = format!("{CACHE}(cached as any) = null;\n");
    assert!(
        factory_entry_names(&factory_cast).is_empty(),
        "factory cast"
    );
    let bang = format!("{CACHE}cached! = null;\n");
    assert!(factory_entry_names(&bang).is_empty(), "non-null target");
    let decorated_class = CACHE.replace(
        "export class Cached<T> {",
        "@seal\nexport class Cached<T> {",
    );
    assert!(
        factory_entry_names(&decorated_class).is_empty(),
        "decorated class"
    );
    let decorated_getter = CACHE.replace("  get value(): T {", "  @memo\n  get value(): T {");
    assert!(
        factory_entry_names(&decorated_getter).is_empty(),
        "decorated getter"
    );
}

#[test]
fn typed_array_declaration_preserves_factory_getter_and_index_write_refuses() -> Result<(), String>
{
    let typed = READ_TEST.replace(
        "  let runs = 0;",
        "  const notes: string[] = [];\n  let runs = 0;",
    );
    assert_related("factory-typed-array", CACHE, &typed)?;
    let replaced = typed.replace(
        "  expect(box.value).toBe(1);",
        "  box['value'] = 42 as never;\n  expect(box.value).toBe(1);",
    );
    assert_no_static_path("factory-computed-replacement", CACHE, &replaced)
}

/// #21710: assigning another function's `.prototype` from this class's
/// prototype is a read of the class prototype, not a replacement.
#[test]
fn class_prototype_rhs_read_still_records_factory_entry() {
    let aliased = format!("{CACHE}cached.prototype = Cached.prototype;\n");
    assert_eq!(factory_entry_names(&aliased), ["cached"]);
}

const NUM_FACTORY: &str = "export default class Num {\n  limit = 0;\n  min(n: number) { return n >= this.limit; }\n}\nexport function create() { return new Num(); }\n";

const NUM_CHANGED: &str = "return n >= this.limit;";

const NUM_TEST: &str = "import { create } from '../src/number';\n\ntest('m', () => {\n  const s = create();\n  expect(s.min(0)).toBe(true);\n});\n";

fn min_finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    let changed = NUM_CHANGED.replace(">=", ">");
    let line = owner_source
        .lines()
        .position(|line| line.contains(NUM_CHANGED))
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/number.ts"), owner_source)?;
    ts_write_file(&root.join("test/n.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/number.ts", &[(line, &changed)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::min"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `min`"))
}

#[test]
fn yup_style_create_prototype_alias_still_relates_with_statements_after_wire() -> Result<(), String>
{
    let owner =
        format!("{NUM_FACTORY}create.prototype = Num.prototype;\nexport const schemaMeta = 1;\n");
    let finding = min_finding("yup-prototype-read-trailing", &owner, NUM_TEST)?;
    assert!(
        !finding.related_tests.is_empty(),
        "factory receiver relates when only later exports follow the wire"
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn yup_style_create_prototype_alias_still_relates() -> Result<(), String> {
    let owner = format!("{NUM_FACTORY}create.prototype = Num.prototype;\n");
    let finding = min_finding("yup-prototype-read", &owner, NUM_TEST)?;
    assert!(
        !finding.related_tests.is_empty(),
        "factory receiver relates"
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn stored_class_prototype_read_still_withholds_factory_reach() -> Result<(), String> {
    let patched = "(): any => 9";
    let owner =
        format!("{NUM_FACTORY}const p = Num.prototype satisfies any;\np.min = {patched};\n");
    let finding = min_finding("stored-prototype-read", &owner, NUM_TEST)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn genuine_class_prototype_member_write_still_withholds_factory() {
    let owner = format!("{NUM_FACTORY}Num.prototype.extra = () => true;\n");
    let names = extract_owners(Path::new("src/number.ts"), &owner)
        .into_iter()
        .find(|candidate| candidate.name == "min")
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .filter(|entry| entry.instance_factory)
                .map(|entry| entry.name)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(names.is_empty(), "prototype member write withholds factory");
}
