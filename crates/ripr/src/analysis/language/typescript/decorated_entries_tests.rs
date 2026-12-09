#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

const AUDITED: &str = r#"
export function audited(_target: object, key: string, descriptor: PropertyDescriptor): void {
  const original = descriptor.value as (...args: number[]) => number;
  descriptor.value = function (this: unknown, ...args: number[]): number {
    calls.push(key);
    return original.apply(this, args) + 1;
  };
}

export class Ledger {
  @audited
  add(a: number, b: number): number {
    return a + b;
  }
}
"#;

fn observes(observed: &str, body: &str, class: &str, method: &str) -> bool {
    super::super::classifier::ts_observes_decorated_method_call(
        observed,
        body,
        &[class.to_string()],
        method,
    )
}

fn decorator_entries(source: &str) -> Vec<TypeScriptModuleEntry> {
    extract_owners(Path::new("src/audited.ts"), source)
        .into_iter()
        .find(|owner| owner.name == "audited" && owner.owner_kind == OwnerKind::Function)
        .map(|owner| owner.module_entries)
        .unwrap_or_default()
}

fn assert_no_decorated_entry(source: &str) {
    assert!(
        decorator_entries(source)
            .iter()
            .all(|entry| entry.decorated.is_none()),
        "expected no decorated entry for:\n{source}"
    );
}

#[test]
fn pass_through_decorator_records_its_decorated_method_and_return_lines() {
    let entries = decorator_entries(AUDITED);
    assert_eq!(entries.len(), 1, "expected one entry, got {entries:?}");
    assert_eq!(entries[0].name, "add");
    assert_eq!(
        entries[0].decorated,
        Some(TypeScriptDecoratedMethod {
            class_name: "Ledger".to_string(),
            default_export: false,
            return_start_line: 6,
            return_end_line: 6,
        })
    );
}

#[test]
fn result_replacing_wrapper_records_no_entry() {
    assert_no_decorated_entry(&AUDITED.replace(
        "return original.apply(this, args) + 1;",
        "return cache.get(args[0]) as number;",
    ));
}

#[test]
fn conditional_or_logical_return_records_no_entry() {
    for returned in [
        "return cache.has(1) ? cache.get(1) : original.apply(this, args);",
        "return original.apply(this, args) || 0;",
        "return stored && original.apply(this, args);",
    ] {
        assert_no_decorated_entry(
            &AUDITED.replace("return original.apply(this, args) + 1;", returned),
        );
    }
}

#[test]
fn wrapper_reading_outside_state_records_no_entry() {
    assert_no_decorated_entry(&AUDITED.replace(
        "return original.apply(this, args) + 1;",
        "return original.apply(this, args) + offset;",
    ));
}

#[test]
fn wrapper_with_earlier_control_flow_or_async_records_no_entry() {
    assert_no_decorated_entry(
        &AUDITED.replace("calls.push(key);", "if (args.length === 0) { return 0; }"),
    );
    assert_no_decorated_entry(&AUDITED.replace("function (this", "async function (this"));
    assert_no_decorated_entry(&AUDITED.replace(
        "return original.apply(this, args) + 1;",
        "try { return original.apply(this, args); } finally { calls.push(key); }",
    ));
}

#[test]
fn descriptor_members_beyond_value_record_no_entry() {
    assert_no_decorated_entry(&AUDITED.replace(
        "calls.push(key);",
        "descriptor.writable = false; calls.push(key);",
    ));
    assert_no_decorated_entry(&AUDITED.replace(
        "const original =",
        "descriptor.enumerable = false; const original =",
    ));
}

#[test]
fn only_a_lone_bare_method_decorator_is_an_application() {
    for class in [
        "@audited(3)\n  add(a: number, b: number) { return a + b; }",
        "@other\n  @audited\n  add(a: number, b: number) { return a + b; }",
        "@audited\n  static add(a: number, b: number) { return a + b; }",
        "@audited\n  get total() { return 1; }",
        "@audited\n  amount = 1;",
    ] {
        let source = AUDITED.replace(
            "@audited\n  add(a: number, b: number): number {\n    return a + b;\n  }",
            class,
        );
        assert_no_decorated_entry(&source);
    }
    assert_no_decorated_entry(
        &AUDITED.replace("export class Ledger", "@sealed\nexport class Ledger"),
    );
}

#[test]
fn a_decorator_with_two_declarations_or_no_application_records_no_entry() {
    let duplicated =
        format!("{AUDITED}\nfunction audited(a: object, b: string, c: PropertyDescriptor) {{}}\n");
    assert_no_decorated_entry(&duplicated);
    assert_no_decorated_entry(&AUDITED.replace("@audited\n  add", "add"));
}

#[test]
fn decorated_call_must_be_on_a_receiver_of_the_decorated_class() {
    let body = "const l = new Ledger();\n  l.add(1, 1);";
    assert!(observes("new Ledger().add(2, 3)", "", "Ledger", "add"));
    assert!(observes("new Ledger(5).add(2, 3)", "", "Ledger", "add"));
    assert!(observes("l.add(2, 3)", body, "Ledger", "add"));
    assert!(!observes("new Other().add(2, 3)", body, "Ledger", "add"));
    assert!(!observes("o.add(2, 3)", body, "Ledger", "add"));
    assert!(!observes("new Ledger().total(2, 3)", body, "Ledger", "add"));
    assert!(!observes("makeLedger().add(2, 3)", body, "Ledger", "add"));
}

#[test]
fn decorated_call_refuses_a_method_replaced_in_the_test() {
    for body in [
        "const l = new Ledger();\n  l.add = () => 99;",
        "const l = new Ledger();\n  Ledger.prototype.add = () => 99;",
        "const l = new Ledger();\n  jest.spyOn(l, \"add\").mockReturnValue(99);",
        "const l = new Ledger();\n  l. add = () => 99;",
        "const l = new Ledger();\n  l\n    .add = () => 99;",
        "const l = new Ledger();\n  l./* swap */add = () => 99;",
        "const l = new Ledger();\n  l['add'] = () => 99;",
        "const l = new Ledger();\n  l[name] = () => 99;",
        "const l = new Ledger();\n  [l.add] = [() => 99];",
        "const l = new Ledger();\n  ({ add: l.add } = { add: () => 99 });",
        "const l = new Ledger();\n  run(l.add);",
        "const l = new Ledger();\n  Object.assign(l, { add: () => 99 });",
        "const l = new Ledger();\n  Object.defineProperty(l, 'add', { value: () => 99 });",
        "const l = new Ledger();\n  const u = \"http://x\"; l.add = () => 99;",
        "const l = new Ledger();\n  const g = \"src/**/*.ts\";\n  l.add = () => 99;",
        "const l = new Ledger();\n  const t = `//`; l.add = () => 99;",
    ] {
        assert!(!observes("l.add(2, 3)", body, "Ledger", "add"), "{body}");
    }
    assert!(observes(
        "l.add(2, 3)",
        "const l = new Ledger();\n  const added = l.add(2, 3);",
        "Ledger",
        "add"
    ));
}

#[test]
fn replacement_descriptor_or_outer_control_flow_records_no_entry() {
    assert_no_decorated_entry(&AUDITED.replace(
        "  };\n}\n",
        "  };\n  return { value: function () { return 99; } };\n}\n",
    ));
    assert_no_decorated_entry(&AUDITED.replace(
        "  descriptor.value = function",
        "  if (key === \"x\") { return; }\n  descriptor.value = function",
    ));
    assert_no_decorated_entry(&AUDITED.replace(
        "  descriptor.value = function",
        "  Object.defineProperty(target, key, { value: 1 });\n  descriptor.value = function",
    ));
}

#[test]
fn returned_value_must_be_the_originals_result_combined_only_by_add_or_subtract() {
    for returned in [
        "return (original.apply(this, args) + 1, 99);",
        "return [original.apply(this, args)][0];",
        "return original.apply(this, args) * 0 + 99;",
        "return original.apply(this, args) + original.apply(this, args);",
        "return 99 + 1;",
        "return original.apply(null, args) + 1;",
        "return original?.apply(this, args) + 1;",
        "return String(original.apply(this, args));",
    ] {
        assert_no_decorated_entry(
            &AUDITED.replace("return original.apply(this, args) + 1;", returned),
        );
    }
    for returned in [
        "return original.apply(this, args);",
        "return original.call(this, key) - 1;",
        "return (original.apply(this, args) as number) + 1;",
    ] {
        assert_eq!(
            decorator_entries(&AUDITED.replace("return original.apply(this, args) + 1;", returned))
                .len(),
            1,
            "{returned}"
        );
    }
}

#[test]
fn decorated_call_must_be_the_whole_asserted_value_on_a_single_bound_receiver() {
    let body = "const l = new Ledger();";
    assert!(observes("l.add(2, 3)", body, "Ledger", "add"));
    assert!(observes("(l.add(2, 3))", body, "Ledger", "add"));
    assert!(observes("await l.add(2, 3)", body, "Ledger", "add"));
    for observed in [
        "typeof new Ledger().add(2, 3)",
        "new Ledger().add(2, 3) > 0",
        "true ? 5 : l.add(2, 3)",
        "5 || l.add(2, 3)",
        "l.add(2, 3) + l.add(1, 1)",
    ] {
        assert!(!observes(observed, body, "Ledger", "add"), "{observed}");
    }
    // A receiver that is reassigned, redeclared in a nested scope, or bound
    // as a parameter is not known to be the decorated class.
    for body in [
        "let l = new Ledger();\n  l = { add: (x, y) => x + y };",
        "const l = new Ledger();\n  { const l = { add: (x, y) => x + y }; }",
        "const l = new Ledger();\n  run((l) => 1);",
        "l = new Ledger();",
    ] {
        assert!(!observes("l.add(2, 3)", body, "Ledger", "add"), "{body}");
    }
}

#[test]
fn rebindable_capture_or_shadowed_original_records_no_entry() {
    assert_no_decorated_entry(&AUDITED.replace("const original", "let original").replace(
        "  descriptor.value = function",
        "  original = () => 99;\n  descriptor.value = function",
    ));
    assert_no_decorated_entry(&AUDITED.replace("const original", "var original"));
    assert_no_decorated_entry(&AUDITED.replace(
        "function (this: unknown, ...args",
        "function (this: unknown, original, ...args",
    ));
    assert_eq!(decorator_entries(AUDITED).len(), 1);
}

#[test]
fn instance_field_or_constructor_assignment_hides_the_decorated_method() {
    for hiding in [
        "  add = (a: number, b: number): number => 99;\n",
        "  add: (a: number, b: number) => number = () => 99;\n",
        "  accessor add = 1;\n",
        "  [dynamic] = 1;\n",
        "  constructor() { this.add = () => 99; }\n",
        "  constructor() { this [\"add\"] = () => 99; }\n",
        "  constructor() { this\n    .add\n    = () => 99; }\n",
    ] {
        assert_no_decorated_entry(&AUDITED.replace(
            "export class Ledger {\n",
            &format!("export class Ledger {{\n{hiding}"),
        ));
    }
    // A static field of the same name does not hide the instance method.
    assert_eq!(
        decorator_entries(&AUDITED.replace(
            "export class Ledger {\n",
            "export class Ledger {\n  static add = 1;\n"
        ))
        .len(),
        1
    );
}

#[test]
fn typed_or_arrow_parameter_shadowing_the_receiver_is_refused() {
    for body in [
        "const l = new Ledger(); [new Other()].forEach((l: Other) => expect(l.add(2, 3)).toBe(99));",
        "const l = new Ledger(); xs.forEach((a, l: Other) => expect(l.add(2, 3)).toBe(99));",
        "const l = new Ledger(); xs.forEach(l => expect(l.add(2, 3)).toBe(99));",
        "const l = new Ledger(); xs.forEach((l = other) => expect(l.add(2, 3)).toBe(99));",
        "const l = new Ledger(); xs.forEach((l?: Other) => expect(l.add(2, 3)).toBe(99));",
    ] {
        assert!(!observes("l.add(2, 3)", body, "Ledger", "add"), "{body}");
    }
    assert!(observes(
        "l.add(2, 3)",
        "const l = new Ledger();",
        "Ledger",
        "add"
    ));
}

#[test]
fn only_a_plain_function_expression_wrapper_is_admitted() {
    assert_no_decorated_entry(&AUDITED.replace(
        "function (this: unknown, ...args: number[]): number {\n    calls.push(key);\n    return original.apply(this, args) + 1;\n  };",
        "(...args: number[]): number => {\n    calls.push(key);\n    return original.apply(this, args) + 1;\n  };",
    ));
    assert_no_decorated_entry(&AUDITED.replace(
        "descriptor.value = function (this: unknown, ...args: number[]): number {\n    calls.push(key);\n    return original.apply(this, args) + 1;\n  };",
        "descriptor.value = (function (this: unknown, ...args: number[]): number {\n    calls.push(key);\n    return original.apply(this, args) + 1;\n  });",
    ));
    assert_eq!(decorator_entries(AUDITED).len(), 1);
}

fn memo_source(declaration: &str, wrapper_body: &str) -> String {
    format!(
        r#"
export function audited(_target: object, _key: string, descriptor: PropertyDescriptor): void {{
  const original = descriptor.value as (n: number) => number;
  {declaration}
  descriptor.value = function (this: unknown, n: number): number {{
{wrapper_body}
  }};
}}

export class Calc {{
  @audited
  square(n: number): number {{
    return n * n;
  }}
}}
"#
    )
}

const MEMO_CACHE: &str = "const cache = new Map<number, number>();";
const MEMO_BODY: &str = "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n) + 1);
    }
    return cache.get(n) as number;";

#[test]
fn memoizing_decorator_records_the_cache_set_lines() {
    let entries = decorator_entries(&memo_source(MEMO_CACHE, MEMO_BODY));
    assert_eq!(entries.len(), 1, "expected one entry, got {entries:?}");
    assert_eq!(entries[0].name, "square");
    assert_eq!(
        entries[0].decorated,
        Some(TypeScriptDecoratedMethod {
            class_name: "Calc".to_string(),
            default_export: false,
            return_start_line: 7,
            return_end_line: 7,
        })
    );
    // A braceless guard with the set on its own line and a non-null return
    // are the same idiom.
    let braceless = "    if (!cache.has(n))
      cache.set(n, original.call(this, n));
    return cache.get(n)!;";
    assert_eq!(
        decorator_entries(&memo_source(MEMO_CACHE, braceless)).len(),
        1,
        "a braceless guard and a non-null return are the same idiom"
    );
    // A set sharing its line with the guard: an edit there can disable the
    // memo (`if (true) cache.set(..)`) without changing any result.
    let shared = "    if (!cache.has(n)) cache.set(n, original.call(this, n));
    return cache.get(n)!;";
    assert_no_decorated_entry(&memo_source(MEMO_CACHE, shared));
}

#[test]
fn memoizing_decorator_refuses_a_cache_that_can_hold_other_values() {
    // Prefilled, rebindable, or not a Map: `get` can return a value `set`
    // never computed.
    for declaration in [
        "const cache = new Map<number, number>([[4, 99]]);",
        "let cache = new Map<number, number>();",
        "const cache = new WeakMap<object, number>();",
        "const cache = makeCache();",
        "",
    ] {
        assert_no_decorated_entry(&memo_source(declaration, MEMO_BODY));
    }
    // Any other use of the cache name can clear, prefill or leak it.
    let leaked = memo_source(
        "const cache = new Map<number, number>(); registry.push(cache);",
        MEMO_BODY,
    );
    assert_no_decorated_entry(&leaked);
}

#[test]
fn memoizing_decorator_refuses_mismatched_keys_and_extra_flow() {
    for body in [
        // `get` reads another key than `set` wrote.
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
    }
    return cache.get(0) as number;",
        "    if (!cache.has(n)) {
      cache.set(n + 1, original.call(this, n));
    }
    return cache.get(n) as number;",
        // An else branch, an extra statement, or a combined return.
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
    } else {
      calls.push(n);
    }
    return cache.get(n) as number;",
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
      calls.push(n);
    }
    return cache.get(n) as number;",
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
    }
    return (cache.get(n) as number) + 1;",
        // A guard that is not `!cache.has(key)`.
        "    if (cache.has(n)) {
      cache.set(n, original.call(this, n));
    }
    return cache.get(n) as number;",
        // The stored value is not the original's result, or rebinds the key.
        "    if (!cache.has(n)) {
      cache.set(n, 99);
    }
    return cache.get(n) as number;",
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, (n = 5)));
    }
    return cache.get(n) as number;",
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n) || 0);
    }
    return cache.get(n) as number;",
    ] {
        assert_no_decorated_entry(&memo_source(MEMO_CACHE, body));
    }
    // `get` reads another identifier key than `set` wrote.
    let other_key = memo_source(
        MEMO_CACHE,
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
    }
    return cache.get(m) as number;",
    )
    .replace("n: number)", "n: number, m: number)");
    assert!(other_key.contains("m: number)"), "fixture must declare `m`");
    assert_no_decorated_entry(&other_key);
    // A destructured or rest parameter can hide a default that rebinds the
    // key.
    for parameters in [
        "n: number, { bump = () => { n = 0; } }: { bump?: () => void }",
        "n: number, ...[bump = () => { n = 0; }]: Array<() => void>",
    ] {
        let hidden =
            memo_source(MEMO_CACHE, MEMO_BODY).replace("n: number)", &format!("{parameters})"));
        assert!(
            hidden.contains("bump = "),
            "fixture must carry the hidden default"
        );
        assert_no_decorated_entry(&hidden);
    }
}

#[test]
fn memoizing_decorator_refuses_a_map_that_may_not_be_the_global() {
    // `Map` rebound or patched anywhere in the file, an escape that spells a
    // name the counts cannot see, or dynamic evaluation: the cache may not be
    // a plain Map.
    let base = memo_source(MEMO_CACHE, MEMO_BODY);
    for prefix in [
        "import { Map } from \"immutable\";\n",
        "class Map<K, V> { get(_k: K): V | undefined { return undefined; } }\n",
        "const Map = FakeMap;\n",
        "Map.prototype.get = () => 99;\n",
        "const M\\u0061p = FakeMap;\n",
        "eval(\"ca\" + \"che.set(4, 99)\");\n",
        "new Function(\"return 1\")();\n",
        "(globalThis as any)[\"Ma\" + \"p\"] = FakeMap;\n",
        "(globalThis as any)[\"\\x4dap\"].prototype.get = () => 99;\n",
        "Reflect.set(window, String.fromCharCode(77, 97, 112), FakeMap);\n",
        "self[`M${\"ap\"}`] = FakeMap;\n",
        "global[\"\\115ap\"] = FakeMap;\n",
        "(() => 0).constructor(\"this.M\" + \"ap = FakeMap\")();\n",
        "Object.setPrototypeOf(FakeMap, null);\n",
        "const d = Object.getOwnPropertyDescriptors(Object.getPrototypeOf(() => 0));\n",
        "const p = ({} as any).__proto__;\n",
        "Reflect.ownKeys({});\n",
        "window.name = \"\";\n",
        "const c = String.fromCharCode(77);\n",
        "const o = Object.prototype;\n",
    ] {
        assert_no_decorated_entry(&format!("{prefix}{base}"));
    }
    let escaped = memo_source(
        MEMO_CACHE,
        "    if (!cache.has(n)) {
      cache.set(n, original.call(this, n));
    }
    \\u0063ache.set(4, 99);
    return cache.get(n) as number;",
    );
    assert_no_decorated_entry(&escaped);
    // A `set` split over lines records no range.
    let split = memo_source(
        MEMO_CACHE,
        "    if (!cache.has(n)) {
      cache.set(
        n,
        original.call(this, n),
      );
    }
    return cache.get(n) as number;",
    );
    assert_no_decorated_entry(&split);
    // A sloppy-mode `arguments` passed to the original aliases the key.
    let aliased = memo_source(
        MEMO_CACHE,
        "    if (!cache.has(n)) cache.set(n, original.call(this, arguments));
    return cache.get(n) as number;",
    );
    assert_no_decorated_entry(&aliased);
    // A default parameter can close over the key and rebind it.
    let defaulted = memo_source(MEMO_CACHE, MEMO_BODY).replace(
        "function (this: unknown, n: number)",
        "function (this: unknown, n: number, bump = () => { n = n + 1; })",
    );
    assert!(
        defaulted.contains("bump = "),
        "fixture must carry the default"
    );
    assert_no_decorated_entry(&defaulted);
    // A script without `export` may run sloppy, where `this` is the global.
    let script = memo_source(MEMO_CACHE, MEMO_BODY).replace("export ", "");
    assert!(!script.contains("export"), "fixture must drop every export");
    assert_no_decorated_entry(&script);
}
