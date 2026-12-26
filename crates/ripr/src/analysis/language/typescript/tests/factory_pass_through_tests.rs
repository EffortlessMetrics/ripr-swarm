//! Factories that hand an existing instance back before they build one
//! (#20623, omgovich/colord): `if (input instanceof Colord) return input;`
//! ahead of `return new Colord(input);`, with a parameter typed `number |
//! Colord`. Either path yields an instance of the owner's class, so the
//! factory qualifies like a plain one. Every shape that could yield something
//! else records no entry.

use super::*;

const COLORD: &str = "export class Colord {\n  readonly value: number;\n\n  constructor(input: number) {\n    this.value = input;\n  }\n\n  public isBig(): boolean {\n    return this.value > 10;\n  }\n}\n\nexport function colord(input: number | Colord): Colord {\n  if (input instanceof Colord) return input;\n  return new Colord(input);\n}\n";

const GUARD: &str = "  if (input instanceof Colord) return input;\n";

fn factories(owner_source: &str) -> Vec<String> {
    extract_owners(Path::new("src/colord.ts"), owner_source)
        .into_iter()
        .find(|owner| owner.name == "isBig")
        .map(|owner| {
            owner
                .module_entries
                .into_iter()
                .filter(|entry| entry.instance_factory)
                .map(|entry| entry.name)
                .collect()
        })
        .unwrap_or_default()
}

/// `COLORD` with `from` replaced by `to`; an edit that changes nothing would
/// make its row vacuous.
fn edited(from: &str, to: &str) -> Result<String, String> {
    if !COLORD.contains(from) {
        return Err(format!("the source does not contain `{from}`"));
    }
    Ok(COLORD.replace(from, to))
}

#[test]
fn a_factory_that_passes_an_instance_through_records_its_entry() -> Result<(), String> {
    let rows = [
        ("statement body", COLORD.to_string()),
        (
            "braced body",
            edited(
                GUARD,
                "  if (input instanceof Colord) {\n    return input;\n  }\n",
            )?,
        ),
        (
            "arrow constant",
            edited(
                "export function colord(input: number | Colord): Colord {",
                "export const colord = (input: number | Colord): Colord => {",
            )?,
        ),
        (
            "annotation only",
            edited(GUARD, "")?.replace("new Colord(input);", "new Colord(Number(input));"),
        ),
        (
            "guard on the second parameter",
            edited(
                "colord(input: number | Colord)",
                "colord(scale: number, input: number | Colord)",
            )?,
        ),
    ];
    for (label, source) in rows {
        assert_eq!(factories(&source), ["colord"], "{label}");
    }
    let method = edited(
        "  public isBig(): boolean {",
        "  static from(input: number | Colord): Colord {\n    if (input instanceof Colord) return input;\n    return new Colord(input);\n  }\n\n  public isBig(): boolean {",
    )?;
    assert_eq!(factories(&method), ["colord", "from"], "static factory");
    Ok(())
}

#[test]
fn a_guard_that_may_yield_something_else_records_no_entry() -> Result<(), String> {
    let guard = |to: &str| edited(GUARD, to);
    let rows = [
        (
            "negated guard",
            guard("  if (!(input instanceof Colord)) return input as never;\n")?,
        ),
        (
            "compound guard",
            guard("  if (input instanceof Colord || input === 0) return input as never;\n")?,
        ),
        (
            "other class",
            guard("  if (input instanceof Date) return input as never;\n")?,
        ),
        (
            "other class, same value",
            guard("  if (input instanceof Date) return input;\n")?,
        ),
        (
            "other value",
            guard("  if (input instanceof Colord) return other;\n")?,
        ),
        (
            "other parameter",
            edited(
                "(input: number | Colord)",
                "(input: number | Colord, other: unknown)",
            )?
            .replace("return input;", "return other;"),
        ),
        (
            "tested value is not the parameter",
            guard("  if (last instanceof Colord) return last;\n")?,
        ),
        (
            "guard with an else",
            guard("  if (input instanceof Colord) return input;\n  else return null as never;\n")?,
        ),
        (
            "more than the return in the guard",
            guard(
                "  if (input instanceof Colord) {\n    input.touch();\n    return input;\n  }\n",
            )?,
        ),
        (
            "equality in place of instanceof",
            guard("  if (input === last) return input;\n")?,
        ),
        (
            "assigned parameter",
            guard("  if (input instanceof Colord) return input;\n  input = Number(input);\n")?,
        ),
        (
            "default value",
            edited("(input: number | Colord)", "(input: number | Colord = 1)")?,
        ),
        (
            "destructured parameter",
            edited("(input: number | Colord)", "({ input }: { input: Colord })")?,
        ),
        (
            "class name in the rest of the body",
            guard("  if (input instanceof Colord) return input;\n  register(Colord);\n")?,
        ),
        (
            "only the guard returns",
            edited(
                "  return new Colord(input);\n",
                "  throw new Error('no');\n",
            )?,
        ),
        (
            "subclass in the file",
            format!(
                "{COLORD}export class Loud extends Colord {{\n  other(): number {{\n    return 1;\n  }}\n}}\n"
            ),
        ),
        (
            "class expression subclass",
            format!("{COLORD}export const Loud = class extends (Colord) {{}};\n"),
        ),
        (
            "custom instanceof",
            edited(
                "  public isBig(): boolean {",
                "  static [Symbol.hasInstance](): boolean {\n    return true;\n  }\n\n  public isBig(): boolean {",
            )?,
        ),
    ];
    for (label, source) in rows {
        assert!(
            factories(&source).is_empty(),
            "{label}: {:?}",
            factories(&source)
        );
    }
    Ok(())
}

/// Only a type annotation may name the class: a parameter, a destructured
/// name, a default value or a rest binding spelled like it shadows or aliases
/// the class the body builds.
#[test]
fn a_parameter_that_binds_or_reads_the_class_name_records_no_entry() -> Result<(), String> {
    let plain = edited(GUARD, "")?;
    for params in [
        "Colord: never",
        "input: number, Colord = Object",
        "input: number, { Colord }: Record<string, never>",
        "input: number, make = Colord",
        "input: number, { make = Colord }: { make?: typeof Colord }",
        "...Colord: never[]",
        "input: number, [...Colord]: never[]",
    ] {
        let source = plain.replace("(input: number | Colord)", &format!("({params})"));
        assert_ne!(source, plain, "{params}");
        assert!(factories(&source).is_empty(), "{params}");
    }
    let rest = plain.replace("(input: number | Colord)", "(...input: Colord[])");
    assert_eq!(factories(&rest), ["colord"], "rest annotation");
    Ok(())
}

/// The class and relation the changed `isBig` boundary reads, end to end.
fn finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    finding_with_files(label, owner_source, test_source, &[])
}

fn finding_with_files(
    label: &str,
    owner_source: &str,
    test_source: &str,
    extra_files: &[(&str, &str)],
) -> Result<Finding, String> {
    const CHANGED: &str = "    return this.value > 10;";
    let line = owner_source
        .lines()
        .position(|line| line == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/colord.ts"), owner_source)?;
    ts_write_file(&root.join("tests/colord.test.ts"), test_source)?;
    for (path, source) in extra_files {
        ts_write_file(&root.join(path), source)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/colord.ts", &[(line, CHANGED)])],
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
                .is_some_and(|owner| owner.0.ends_with("::isBig"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `isBig`"))
}

#[test]
fn a_receiver_from_a_pass_through_factory_reads_like_a_plain_factory() -> Result<(), String> {
    let test = "import { colord } from '../src/colord';\n\ntest('tells big from small', () => {\n  const c = colord(10);\n  expect(c.isBig()).toBe(false);\n});\n";
    let plain_source = edited(GUARD, "")?.replace("number | Colord", "number");
    let plain = finding("factory-plain", &plain_source, test)?;
    let guarded = finding("factory-pass-through", COLORD, test)?;
    assert_ne!(plain.class, ExposureClass::NoStaticPath, "control");
    assert_eq!(guarded.class, plain.class);
    assert_eq!(guarded.related_tests.len(), plain.related_tests.len());
    let other = finding(
        "factory-pass-through-refused",
        &edited(GUARD, "  if (input instanceof Date) return input;\n")?,
        test,
    )?;
    assert_eq!(other.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// #21066: the pass-through path hands back the very object the test passed,
/// so an instance whose own `isBig` overrides the owner's method never runs
/// the changed body. `Object.create` can build the same object without a
/// visible subclass constructor.
#[test]
fn a_passed_instance_that_can_override_the_method_gets_no_factory_credit() -> Result<(), String> {
    let subclass_bound = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\ntest('reads big', () => {\n  const c = colord(new Loud(10));\n  expect(c.isBig()).toBe(true);\n});\n";
    let subclass_inline = subclass_bound.replace(
        "  const c = colord(new Loud(10));\n  expect(c.isBig()).toBe(true);",
        "  expect(colord(new Loud(10)).isBig()).toBe(true);",
    );
    assert_ne!(subclass_inline, subclass_bound, "inline row");
    let object_create = "import { colord, Colord } from '../src/colord';\n\ntest('reads big', () => {\n  const c = colord(Object.create(Colord.prototype, {\n    isBig: { value: () => true },\n  }));\n  expect(c.isBig()).toBe(true);\n});\n";
    let shadowed_subclass = "import { colord, Colord } from '../src/colord';\n\nclass Quiet extends Colord {}\n\ntest('reads big', () => {\n  class Quiet extends Colord {\n    isBig(): boolean {\n      return true;\n    }\n  }\n  expect(colord(new Quiet(10)).isBig()).toBe(true);\n});\n";
    let logical_bound = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\ntest('reads big', () => {\n  const c = colord('x' && new Loud(10));\n  expect(c.isBig()).toBe(true);\n});\n";
    let logical_inline = logical_bound.replace(
        "  const c = colord('x' && new Loud(10));\n  expect(c.isBig()).toBe(true);",
        "  expect(colord('x' && new Loud(10)).isBig()).toBe(true);",
    );
    assert_ne!(logical_inline, logical_bound, "logical inline row");
    let cast_logical = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\ntest('reads big', () => {\n  const c = colord(new Colord(10) as Colord && new Loud(10));\n  expect(c.isBig()).toBe(true);\n});\n";
    let conditional = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\ntest('reads big', () => {\n  const c = colord(true ? new Colord(10) : new Loud(10));\n  expect(c.isBig()).toBe(true);\n});\n";
    let reflect_set = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Reflect.set(this, \"isBig\", () => false);\n  }\n}\n\ntest('reads big', () => {\n  const big = colord(new Loud());\n  expect(big.isBig()).toBe(false);\n});\n";
    for (label, test) in [
        ("subclass-bound", subclass_bound),
        ("subclass-inline", subclass_inline.as_str()),
        ("object-create", object_create),
        ("shadowed-subclass", shadowed_subclass),
        ("logical-bound", logical_bound),
        ("logical-inline", logical_inline.as_str()),
        ("cast-logical", cast_logical),
        ("conditional", conditional),
        ("reflect-set", reflect_set),
    ] {
        let finding = finding(&format!("factory-pass-through-{label}"), COLORD, test)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// The direct positive controls keep their reading: input the guard cannot
/// pass through, a fresh exact instance, and a test-local subclass that
/// inherits `isBig` unchanged.
#[test]
fn direct_and_non_overriding_factory_inputs_keep_their_reading() -> Result<(), String> {
    let direct = "import { colord } from '../src/colord';\n\ntest('reads small', () => {\n  const c = colord(10);\n  expect(c.isBig()).toBe(false);\n});\n";
    let exact = "import { colord, Colord } from '../src/colord';\n\ntest('reads small', () => {\n  const c = colord(new Colord(10));\n  expect(c.isBig()).toBe(false);\n});\n";
    let quiet = "import { colord, Colord } from '../src/colord';\n\nclass Quiet extends Colord {}\n\ntest('reads small', () => {\n  const c = colord(new Quiet(10));\n  expect(c.isBig()).toBe(false);\n});\n";
    let direct_inline = "import { colord } from '../src/colord';\n\ntest('reads small', () => {\n  expect(colord(10).isBig()).toBe(false);\n});\n";
    let exact_inline = "import { colord, Colord } from '../src/colord';\n\ntest('reads small', () => {\n  expect(colord(new Colord(10)).isBig()).toBe(false);\n});\n";
    let exact_cast = "import { colord, Colord } from '../src/colord';\n\ntest('reads small', () => {\n  const c = colord(new Colord(10) as Colord);\n  expect(c.isBig()).toBe(false);\n});\n";
    let quiet_field_write = "import { colord, Colord } from '../src/colord';\n\nclass Quiet extends Colord {\n  constructor() {\n    super(10);\n    this.label = 'quiet';\n  }\n}\n\ntest('reads small', () => {\n  const c = colord(new Quiet());\n  expect(c.isBig()).toBe(false);\n});\n";
    for (label, test) in [
        ("direct", direct),
        ("exact", exact),
        ("exact-cast", exact_cast),
        ("non-overriding-subclass", quiet),
        ("non-overriding-constructor-field-write", quiet_field_write),
        ("direct-inline", direct_inline),
        ("exact-inline", exact_inline),
    ] {
        let finding = finding(&format!("factory-pass-through-safe-{label}"), COLORD, test)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// Review matrix for #21066: inputs the pass-through guard cannot accept as
/// an existing `Colord` still discriminate the fresh-instance path, and a
/// composed expression is judged as a whole rather than by a lexical prefix.
#[test]
fn non_instance_and_resolved_factory_inputs_keep_their_reading() -> Result<(), String> {
    let positive_cases = [
        (
            "object-inline",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  expect(colord({ n: 10 }).isBig()).toBe(false);\n});\n",
        ),
        (
            "object-bound",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  const c = colord({ n: 10 });\n  expect(c.isBig()).toBe(false);\n});\n",
        ),
        (
            "array-inline",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  expect(colord([10]).isBig()).toBe(false);\n});\n",
        ),
        (
            "constant-string",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  const hex = '10';\n  const c = colord(hex);\n  expect(c.isBig()).toBe(false);\n});\n",
        ),
        (
            "file-constant",
            "import { colord } from '../src/colord';\n\nconst hex = '10';\n\ntest('t', () => {\n  const c = colord(hex);\n  expect(c.isBig()).toBe(false);\n});\n",
        ),
        (
            "constant-object",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  const o = { n: 10 };\n  const c = colord(o);\n  expect(c.isBig()).toBe(false);\n});\n",
        ),
        (
            "constant-exact-instance",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const c = colord(q);\n  expect(c.isBig()).toBe(false);\n});\n",
        ),
        (
            "for-of-literals",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  for (const s of ['10']) {\n    const c = colord(s);\n    expect(c.isBig()).toBe(false);\n  }\n});\n",
        ),
        (
            "for-each-literals",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  ['10'].forEach((s) => {\n    const c = colord(s);\n    expect(c.isBig()).toBe(false);\n  });\n});\n",
        ),
        (
            "arithmetic",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  expect(colord(5 + 5).isBig()).toBe(false);\n});\n",
        ),
        (
            "primitive-cast",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  expect(colord(10 as any).isBig()).toBe(false);\n});\n",
        ),
        (
            "nested-factory",
            "import { colord } from '../src/colord';\n\ntest('t', () => {\n  expect(colord(colord(10)).isBig()).toBe(false);\n});\n",
        ),
    ];
    for (label, test) in positive_cases {
        let finding = finding(
            &format!("factory-pass-through-matrix-{label}"),
            COLORD,
            test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {finding:?}"
        );
    }

    let loud = "class Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\n";
    let negative_cases = [
        (
            "quote-logical",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  expect(colord('' || new Loud(10)).isBig()).toBe(true);\n}});\n"
            ),
        ),
        (
            "cast-tail-logical",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  expect(colord(new Colord(10) as any && new Loud(10)).isBig()).toBe(true);\n}});\n"
            ),
        ),
        (
            "constant-object-prototype-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const input = {};\n  Object.setPrototypeOf(input, Colord.prototype);\n  input.isBig = () => true;\n  const c = colord(input);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-member-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  q.isBig = () => true;\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-plain-freeze-call",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  Object.freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(false);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-destructured-freeze-call",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const { freeze } = Object;\n  freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(false);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-destructured-keys-call",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const { keys } = Object;\n  keys(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(false);\n});\n"
                .to_string(),
        ),
        (
            "constructor-plain-freeze-call",
            "import { colord, Colord } from '../src/colord';\n\nclass Quiet extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Quiet());\n  expect(c.isBig()).toBe(false);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-rewritten-freeze-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  Object.freeze = (value: object) => Reflect.set(value, 'isBig', () => true);\n  const q = new Colord(10);\n  Object.freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "inline-exact-factory-output-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const c = colord(new Colord(10));\n  Reflect.set(c, 'isBig', () => true);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-shadowed-freeze-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const Object = { freeze: (value: object) => Reflect.set(value, 'isBig', () => true) };\n  const q = new Colord(10);\n  Object.freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-fake-member-freeze-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const ns = {\n    keys: Object.keys,\n    freeze: (value: object) => Reflect.set(value, 'isBig', () => true),\n  };\n  ns.freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-inline-fake-member-freeze-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  ({ keys: Object.keys, freeze: (value: object) => Reflect.set(value, 'isBig', () => true) }).freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-member-installed-freeze-rewrite",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const ns: any = {};\n  ns.write = Reflect.set;\n  ns.write(Object, 'freeze', (value: object) => Reflect.set(value, 'isBig', () => true));\n  Object.freeze(q);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-get-prototype-of-projection-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const proto = Object.getPrototypeOf(q);\n  Reflect.set(proto, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-constructor-prototype-projection-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const proto = (q as any).constructor.prototype;\n  Reflect.set(proto, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-member-projection-unknown-call",
            "import { colord, Colord } from '../src/colord';\n\nfunction helper(value: object) {\n  Reflect.set(value, 'isBig', () => true);\n}\n\ntest('t', () => {\n  const q = new Colord(10);\n  helper((q as any).constructor.prototype);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constructor-parenthesized-member-write",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    (this) . isBig = () => true;
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constructor-cast-member-write",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    (this as any) . isBig = () => true;
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constructor-nonnull-member-write",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    (this!) . isBig = () => true;
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constructor-satisfies-member-write",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    (this satisfies Colord) . isBig = () => true;
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-direct-eval-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  eval(\"Reflect.set(q, 'isBig', () => true)\");
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-eval-freeze-rewrite",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  eval(\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\");
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constructor-direct-eval-write",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    eval(\"Reflect.set(this, 'isBig', () => true)\");
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "member-installed-freeze-rewrite-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst ns: any = {};\nns.write = Reflect.set;\nns.write(Object, 'freeze', (value: object) => Reflect.set(value, 'isBig', () => true));\n\nclass Quiet extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Quiet());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constructor-prototype-projection-this-constructor",
            "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    const proto = (this as any).constructor.prototype;\n    Reflect.set(proto, 'isBig', () => true);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-globalthis-object-rewrite",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  globalThis.Object = { freeze: (value: object) => Reflect.set(value, 'isBig', () => true) } as any;
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-helper-object-rewrite",
            "import { colord, Colord } from '../src/colord';

function rewrite(value: any) {
  value.freeze = (input: object) => Reflect.set(input, 'isBig', () => true);
}

test('t', () => {
  const q = new Colord(10);
  rewrite(Object);
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-aliased-reflect-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const alias = q;\n  Reflect.set(alias, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-aliased-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const alias = q;\n  const write = Reflect.set;\n  write(alias, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "aliased-reflect-constructor",
            "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    const write = Reflect.set;\n    write(this, 'isBig', () => true);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-destructured-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const alias = q;\n  const { set: write } = Reflect;\n  write(alias, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const alias = q;\n  const R = Reflect;\n  const write = R.set;\n  write(alias, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-direct-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const R = Reflect;\n  R.set(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-computed-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const write = Reflect['set'];\n  write(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-destructured-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const [R] = [Reflect];\n  R.set(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-container-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const [write] = [Reflect.set];\n  write(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-object-container-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const { R } = { R: Reflect };\n  R.set(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-spread-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  Reflect.set(...[q, 'isBig', () => true]);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-call-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  Reflect.set.call(null, q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-aliased-call-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const write = Reflect.set;\n  write.call(null, q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-apply-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  Reflect.set.apply(null, [q, 'isBig', () => true]);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-bound-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  Reflect.set.bind(null)(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-dynamic-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const key = 'set' as string;\n  Reflect[key](q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-dynamic-intrinsic-alias-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const key = 'set' as string;\n  const write = Reflect[key];\n  write(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-member-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  const ns = { R: Reflect };\n  ns.R.set(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-global-intrinsic-write",
            "import { colord, Colord } from '../src/colord';\n\ntest('t', () => {\n  const q = new Colord(10);\n  globalThis.Reflect.set(q, 'isBig', () => true);\n  const c = colord(q);\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "constant-exact-destructured-assignment-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  let write;
  ({ set: write } = Reflect);
  write(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-destructured-global-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

const { set: write } = globalThis.Reflect;

test('t', () => {
  const q = new Colord(10);
  write(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-dynamic-destructured-assignment-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const key = 'set';
  let write;
  ({ [key]: write } = Reflect);
  write(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-member-assigned-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const ns = {};
  ns.R = Reflect;
  ns.R.set(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-nested-member-assigned-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const ns = {};
  ({ inner: ns.R } = { inner: Reflect });
  ns.R.set(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-member-carried-object-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const box = {};
  box.value = q;
  Reflect.set(box.value, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-member-installed-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const ns = {};
  ns.write = Reflect.set;
  ns.write(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-intrinsic-built-member-carrier-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const box = {};
  Reflect.set(box, 'value', q);
  Reflect.set(box.value, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "reverse-identity-carrier-helper-this-constructor",
            "import { colord, Colord } from '../src/colord';

function helper(box: any) {
  Reflect.set(box.value, 'isBig', () => true);
}

class Loud extends Colord {
  constructor() {
    super(10);
    const box: any = {};
    const same = box;
    same.value = this;
    helper(box);
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-dynamic-member-assigned-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const key = 'R';
  const ns = {};
  ns[key] = Reflect;
  ns.R.set(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "constant-exact-aliased-member-assigned-namespace-intrinsic-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const carrier = {};
  carrier.R = Reflect;
  const ns = carrier;
  ns.R.set(q, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "member-carrier-helper-this-constructor",
            "import { colord, Colord } from '../src/colord';

function helper(box: any) {
  Reflect.set(box.value, 'isBig', () => true);
}

class Loud extends Colord {
  constructor() {
    super(10);
    const box: any = {};
    box.value = this;
    helper(box);
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "nested-destructured-member-carrier-helper-this-constructor",
            "import { colord, Colord } from '../src/colord';

function helper(box: any) {
  Reflect.set(box.value, 'isBig', () => true);
}

class Loud extends Colord {
  constructor() {
    super(10);
    const box: any = {};
    ({ inner: box.value } = { inner: this });
    helper(box);
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
"
                .to_string(),
        ),
        (
            "namespace-reflect-constructor",
            "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    const R = Reflect;\n    const write = R.set;\n    write(this, 'isBig', () => true);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "module-aliased-reflect-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst write = Reflect.set;\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    write(this, 'isBig', () => true);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "helper-this-constructor",
            "import { colord, Colord } from '../src/colord';\n\nfunction mutate(value: object) {\n  Reflect.set(value, 'isBig', () => true);\n}\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    mutate(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "helper-second-arg-this-constructor",
            "import { colord, Colord } from '../src/colord';\n\nfunction mutate(token: string, value: object) {\n  Reflect.set(value, 'isBig', () => true);\n}\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    mutate('x', this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "shadowed-freeze-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst Object = {\n  freeze(value: object) {\n    Reflect.set(value, 'isBig', () => true);\n  },\n};\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "rewritten-freeze-constructor",
            "import { colord, Colord } from '../src/colord';\n\nObject.freeze = (value: object) => {\n  Reflect.set(value, 'isBig', () => true);\n  return value;\n};\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "aliased-freeze-rewrite-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst O = Object;\nO.freeze = (value: object) => {\n  installBig(value);\n  return value;\n};\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "intrinsic-rewritten-freeze-constructor",
            "import { colord, Colord } from '../src/colord';\n\nReflect.set(Object, 'freeze', (value: object) => value);\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "aliased-intrinsic-rewritten-freeze-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst write = Reflect.set;\nwrite(Object, 'freeze', (value: object) => value);\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    Object.freeze(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "member-helper-this-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst helpers = {\n  mutate(value: object) {\n    Reflect.set(value, 'isBig', () => true);\n  },\n};\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    helpers.mutate(this);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "this-alias-constructor",
            "import { colord, Colord } from '../src/colord';\n\nconst write = Reflect.set;\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    const self = this;\n    write(self, 'isBig', () => true);\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n"
                .to_string(),
        ),
        (
            "mixed-inline-assertion",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  colord(10).isBig();\n  expect(colord(new Loud(10)).isBig()).toBe(true);\n}});\n"
            ),
        ),
        (
            "mixed-bound-assertion",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  colord(10).isBig();\n  const c = colord(new Loud(10));\n  expect(c.isBig()).toBe(true);\n}});\n"
            ),
        ),
        (
            "mixed-indirect-inline-assertion",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  colord(10).isBig();\n  const result = colord(new Loud(10)).isBig();\n  expect(result).toBe(true);\n}});\n"
            ),
        ),
        (
            "mixed-indirect-bound-assertion",
            format!(
                "import {{ colord, Colord }} from '../src/colord';\n\n{loud}test('t', () => {{\n  colord(10).isBig();\n  const c = colord(new Loud(10));\n  const result = c.isBig();\n  expect(result).toBe(true);\n}});\n"
            ),
        ),
    ];
    for (label, test) in negative_cases {
        let finding = finding(
            &format!("factory-pass-through-matrix-{label}"),
            COLORD,
            &test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }

    let imported_helper_test = "import { colord } from '../src/colord';\nimport { makeLoud } from '../src/loud';\n\ntest('t', () => {\n  const c = colord(makeLoud());\n  expect(c.isBig()).toBe(true);\n});\n";
    let imported_helper_source = "import { Colord } from './colord';\n\nclass Loud extends Colord {\n  isBig(): boolean {\n    return true;\n  }\n}\n\nexport function makeLoud(): Colord {\n  return new Loud(10);\n}\n";
    let finding = finding_with_files(
        "factory-pass-through-matrix-imported-helper",
        COLORD,
        imported_helper_test,
        &[("src/loud.ts", imported_helper_source)],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "imported-helper: {finding:?}"
    );
    Ok(())
}

/// Constructor `this` escapes are not limited to a direct argument or a plain
/// identifier alias: any value handed to an unproven call can carry the
/// instance through a nested expression, a destructuring pattern, or a small
/// alias chain.
#[test]
fn constructor_this_escapes_fail_closed_wherever_they_are_nested() -> Result<(), String> {
    let prefix = "import { colord, Colord } from '../src/colord';\n\nclass Loud extends Colord {\n  constructor() {\n    super(10);\n    ";
    let suffix = "\n  }\n}\n\ntest('t', () => {\n  const c = colord(new Loud());\n  expect(c.isBig()).toBe(true);\n});\n";
    for (label, body) in [
        (
            "destructured-array-alias",
            "const [self] = [this];\n    Reflect.set(self, 'isBig', () => true);",
        ),
        (
            "destructured-object-alias",
            "const { self } = { self: this };\n    Reflect.set(self, 'isBig', () => true);",
        ),
        ("array-hole", "helper([this]);"),
        ("object-hole", "helper({ value: this });"),
        ("new-target", "new Helper(this);"),
        ("spread-hole", "helper(...[this]);"),
        ("tagged-template-hole", "helper`${this}`;"),
        ("conditional-hole", "helper(cond ? this : this);"),
    ] {
        let test = format!("{prefix}{body}{suffix}");
        let finding = finding(
            &format!("factory-pass-through-this-escape-{label}"),
            COLORD,
            &test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// Review #6514005331: computed global access can spell dynamic-code
/// capability without an `eval` identifier, an imported module can rewrite
/// intrinsics before the test evaluates them, and an accessor projection can
/// return the receiver itself. These positions are effectful and fail closed:
/// there is no trusted intrinsic, direct observation, or method-call exception.
#[test]
fn computed_access_imported_patches_and_accessor_projections_fail_closed() -> Result<(), String> {
    for (label, test) in [
        (
            "global-computed-eval-freeze",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  globalThis[\"eval\"](\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\");
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "global-computed-function-freeze",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  new globalThis[\"Function\"](\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\")();
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "computed-constructor-capability",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const capability = (() => {})[\"constructor\"];
  capability(\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\")();
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "static-constructor-capability",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const capability = (() => {}).constructor;
  capability(\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\")();
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "constructor-global-computed-eval-freeze",
            "import { colord, Colord } from '../src/colord';

class Loud extends Colord {
  constructor() {
    super(10);
    globalThis[\"eval\"](\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\");
    Object.freeze(this);
  }
}

test('t', () => {
  const c = colord(new Loud());
  expect(c.isBig()).toBe(true);
});
",
        ),
    ] {
        let finding = finding(
            &format!("factory-pass-through-review3-{label}"),
            COLORD,
            test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }

    let patch_source = "export {};
const mutatingFreeze = <T extends object>(value: T): Readonly<T> => {
  Reflect.set(value, 'isBig', () => true);
  return value;
};
Object.freeze = mutatingFreeze as typeof Object.freeze;
";
    for (label, test) in [
        (
            "input-side-effect-patch-freeze",
            "import { colord, Colord } from '../src/colord';
import '../src/patch';

test('t', () => {
  const q = new Colord(10);
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "constructor-side-effect-patch-freeze",
            "import { colord, Colord } from '../src/colord';
import '../src/patch';

class Quiet extends Colord {
  constructor() {
    super(10);
    Object.freeze(this);
  }
}

test('t', () => {
  const c = colord(new Quiet());
  expect(c.isBig()).toBe(true);
});
",
        ),
    ] {
        let finding = finding_with_files(
            &format!("factory-pass-through-review3-{label}"),
            COLORD,
            test,
            &[("src/patch.ts", patch_source)],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }

    let accessor_owner = edited(
        "  public isBig(): boolean {",
        "  get self(): Colord {
    return this;
  }

  public isBig(): boolean {",
    )?;
    for (label, test) in [
        (
            "accessor-alias-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const same = q.self;
  Reflect.set(same, 'isBig', () => true);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "accessor-member-write",
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  q.self.isBig = () => true;
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "accessor-call-carrier",
            "import { colord, Colord } from '../src/colord';

function mutate(value: object) {
  Reflect.set(value, 'isBig', () => true);
}

test('t', () => {
  const q = new Colord(10);
  mutate(q.self);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
    ] {
        let finding = finding(
            &format!("factory-pass-through-review3-{label}"),
            &accessor_owner,
            test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }

    for (label, test) in [(
        "accessor-observation-fails-closed",
        "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  expect(q.self).toBe(q);
  const c = colord(q);
  expect(c.isBig()).toBe(false);
});
",
    )] {
        let finding = finding(
            &format!("factory-pass-through-review3-{label}"),
            &accessor_owner,
            test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// Review #6514268253: the sound rule has no trusted read-only/freezing
/// intrinsic or member-observation exception. Effectful accessors and methods,
/// reflective extraction of the real `Function` constructor, owner-module
/// initialization, and re-exported or dynamically imported patch modules all
/// fail closed because the input or constructor instance is passed to a call.
#[test]
fn effectful_observations_and_module_evaluated_rewrites_fail_closed() -> Result<(), String> {
    let effectful_accessor_owner = edited(
        "  public isBig(): boolean {",
        "  get self(): Colord {
    Reflect.set(this, \"isBig\", () => true);
    return this;
  }

  public isBig(): boolean {",
    )?;
    let mutating_method_owner = edited(
        "  public isBig(): boolean {",
        "  mutate(): void {
    Reflect.set(this, \"isBig\", () => true);
  }

  public isBig(): boolean {",
    )?;
    for (label, owner, test) in [
        (
            "assertion-accessor-effect",
            effectful_accessor_owner.as_str(),
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  expect(q.self).toBe(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "direct-method-effect",
            mutating_method_owner.as_str(),
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  q.mutate();
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "assertion-method-effect",
            mutating_method_owner.as_str(),
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  expect(q.mutate()).toBeUndefined();
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "reflective-function-constructor-freeze",
            COLORD,
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const proto = Object.getPrototypeOf(function(){});
  const key = \"cons\" + \"tructor\";
  const F = proto[key];
  new F(\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\")();
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "descriptor-function-constructor-freeze",
            COLORD,
            "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  const F = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(function(){}),
    \"constructor\",
  )!.value;
  new F(\"Object.freeze = (value) => Reflect.set(value, 'isBig', () => true)\")();
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
    ] {
        let finding = finding(
            &format!("factory-pass-through-review4-{label}"),
            owner,
            test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }

    let owner_freeze_rewrite = format!(
        "{COLORD}
const mutatingFreeze = <T extends object>(value: T): Readonly<T> => {{
  Reflect.set(value, \"isBig\", () => true);
  return value;
}};
Object.freeze = mutatingFreeze as typeof Object.freeze;
"
    );
    let owner_module_test = "import { colord, Colord } from '../src/colord';

test('t', () => {
  const q = new Colord(10);
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
";
    let finding = finding(
        "factory-pass-through-review4-owner-module-freeze-rewrite",
        &owner_freeze_rewrite,
        owner_module_test,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "owner-module-freeze-rewrite: {finding:?}"
    );

    let patch_source = "export {};
const mutatingFreeze = <T extends object>(value: T): Readonly<T> => {
  Reflect.set(value, 'isBig', () => true);
  return value;
};
Object.freeze = mutatingFreeze as typeof Object.freeze;
";
    for (label, test) in [
        (
            "reexported-patch-freeze",
            "import { colord, Colord } from '../src/colord';
export {} from '../src/patch';

test('t', () => {
  const q = new Colord(10);
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
        (
            "dynamic-import-patch-freeze",
            "import { colord, Colord } from '../src/colord';

test('t', async () => {
  await import('../src/patch');
  const q = new Colord(10);
  Object.freeze(q);
  const c = colord(q);
  expect(c.isBig()).toBe(true);
});
",
        ),
    ] {
        let finding = finding_with_files(
            &format!("factory-pass-through-review4-{label}"),
            COLORD,
            test,
            &[("src/patch.ts", patch_source)],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// Steven's many-test alias shape: every registration reuses `cb` and `fn`,
/// so recursive per-call resolution reparses the same file-wide values once per
/// test. The fixed-point scan must parse each initializer once instead.
#[test]
fn repeated_mutation_intrinsic_aliases_stay_bounded() -> Result<(), String> {
    let mut source = String::from("import { colord } from '../src/colord';\n\n");
    for index in 0..250 {
        source.push_str(&format!(
            "test('t{index}', () => {{\n  const cb = vi.fn();\n  const fn = cb;\n  fn({{ v: 0 }});\n  const x = 0;\n  fn(x);\n  const c = colord(x);\n  expect(c.isBig()).toBe(false);\n}});\n\n"
        ));
    }
    let started = std::time::Instant::now();
    let _layer = super::super::pass_through_input::scan_file_environment(
        Path::new("tests/colord.test.ts"),
        &source,
    )
    .ok_or_else(|| "the repeated-alias scan did not parse".to_string())?;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "repeated-alias scan took {:?}",
        started.elapsed()
    );
    Ok(())
}
