use super::*;

const CLASS: &str = "import { decodeThing as decode } from './a';\nexport class Codec {\n  static normalize(p: string) { return decode(p); }\n}\n";
const TEST: &str = "import { test, expect } from 'vitest';\nimport { Codec as C } from '../src/b';\ntest('decode', () => { expect(C.normalize('a%252Fb')).toBe('a/b'); });\n";

fn cases(class: &str, test: &str) -> Files<'static> {
    with(
        with(base(), "src/b.ts", class.to_owned()),
        "tests/b.test.ts",
        test.to_owned(),
    )
}

#[test]
fn named_static_method_reaches_its_bound_import_through_a_barrel() -> Result<(), String> {
    assert_related("direct-class-import", &cases(CLASS, TEST))?;
    let files = cases(CLASS, &TEST.replace("../src/b", "../src/api"));
    assert_related(
        "barrel-class-import",
        &with(
            files,
            "src/api.ts",
            "export { Codec } from './b';".to_owned(),
        ),
    )?;
    let overloaded = CLASS.replace(
        "  static normalize",
        "  static normalize(p: string): string;\n  static normalize",
    );
    assert_related("concrete-overload", &cases(&overloaded, TEST))
}

#[test]
fn static_method_helper_requires_the_unchanged_class_method_and_import() -> Result<(), String> {
    assert_related("static-class-twin", &cases(CLASS, TEST))?;
    // Controls for the refusals below: construction that leaves the class
    // alone and a second alias that does not escape keep the relation.
    assert_related(
        "plain-constructor",
        &cases(
            &CLASS.replace(
                "  static normalize",
                "  x = 0;\n  constructor() { this.x = 1; }\n  static normalize",
            ),
            TEST,
        ),
    )?;
    assert_related(
        "sibling-alias-stable",
        &cases(
            CLASS,
            &TEST.replace("{ Codec as C }", "{ Codec as C, Codec as Alias }"),
        ),
    )?;
    for (label, class) in [
        ("instance", CLASS.replace("static normalize", "normalize")),
        (
            "same-line-overwrite",
            CLASS.replace(
                "return decode(p); }",
                "return decode(p); } static normalize(p: string) { return p; }",
            ),
        ),
        (
            "reflection",
            format!("{CLASS}Reflect.set(Codec, 'normalize', () => '');"),
        ),
        (
            "deferred-class",
            CLASS.replace(
                "return decode(p)",
                "return class Later { read() { return decode(p); } }",
            ),
        ),
        (
            "private",
            CLASS.replace("static normalize", "private static normalize"),
        ),
        (
            "generator",
            CLASS.replace("static normalize", "static *normalize"),
        ),
        (
            "deferred",
            CLASS.replace("return decode(p)", "return () => decode(p)"),
        ),
        (
            "shadowed-helper",
            CLASS.replace(
                "return decode(p)",
                "const decode = (s: string) => s; return decode(p)",
            ),
        ),
        (
            "shadowed-by-local-function",
            CLASS.replace(
                "return decode(p)",
                "function /* local */ decode(s: string) { return s; } return decode(p)",
            ),
        ),
        (
            "shadowed-by-generator",
            CLASS.replace(
                "return decode(p)",
                "function* decode(s: string) { yield s; } return decode(p)",
            ),
        ),
        (
            "type-only-helper",
            CLASS.replace("import {", "import type {"),
        ),
        (
            "object-assign",
            format!("{CLASS}Object.assign(Codec, {{ normalize: () => '' }});"),
        ),
        (
            "static-this",
            CLASS.replace(
                "  static normalize",
                "  static reset() { this.normalize = () => ''; }\n  static normalize",
            ),
        ),
        (
            "computed",
            CLASS.replace("static normalize", "static ['normalize']"),
        ),
        (
            "merged",
            format!("{CLASS}export namespace Codec {{ export const extra = 1; }}"),
        ),
        (
            "constructor-replaces-static",
            CLASS.replace(
                "  static normalize",
                "  constructor() { (this.constructor as typeof Codec).normalize = () => ''; }\n  static normalize",
            ),
        ),
        (
            "constructor-keyed-handle",
            CLASS.replace(
                "  static normalize",
                "  constructor() { const k = 'constructor'; (this[k] as any).normalize = () => ''; }\n  static normalize",
            ),
        ),
        (
            "new-target-replaces-static",
            CLASS.replace(
                "  static normalize",
                "  constructor() { (new.target as any).normalize = () => ''; }\n  static normalize",
            ),
        ),
        (
            "instance-method-replaces-static",
            CLASS.replace(
                "  static normalize",
                "  reset() { Object.getPrototypeOf(this).constructor.normalize = () => ''; }\n  static normalize",
            ),
        ),
        (
            "unicode-escaped-shadow",
            CLASS.replace(
                "normalize(p: string) { return decode(p); }",
                "normalize(d\\u0065code: (s: string) => string) { return decode('a'); }",
            ),
        ),
    ] {
        assert_no_static_path(label, &cases(&class, TEST))?;
    }
    for (label, test) in [
        (
            "type-only-class",
            TEST.replace("import { Codec", "import type { Codec"),
        ),
        (
            "different-receiver",
            TEST.replace("C.normalize", "other. /* member */ C.normalize"),
        ),
        ("bare-namesake", TEST.replace("C.normalize", "normalize")),
        (
            "rebound",
            TEST.replace("expect(C.normalize", "const C = other; expect(C.normalize"),
        ),
        (
            "class-escape",
            TEST.replace(
                "test('decode'",
                "beforeEach(() => Object.assign(C, { normalize: fake }));\ntest('decode'",
            ),
        ),
        (
            "spied",
            TEST.replace(
                "test('decode'",
                "vi.spyOn(C, 'normalize').mockReturnValue('a/b');\ntest('decode'",
            ),
        ),
        (
            "module-mock",
            TEST.replace("test('decode'", "vi.mock('../src/a');\ntest('decode'"),
        ),
        (
            "sibling-alias-escape",
            TEST.replace("{ Codec as C }", "{ Codec as C, Codec as Alias }").replace(
                "test('decode'",
                "beforeEach(() => Object.assign(Alias, { normalize: fake }));\ntest('decode'",
            ),
        ),
        (
            "namespace-escape",
            TEST.replace(
                "test('decode'",
                "import * as M from '../src/b';\nbeforeEach(() => Object.assign(M.Codec, { normalize: fake }));\ntest('decode'",
            ),
        ),
    ] {
        assert_no_static_path(label, &cases(CLASS, &test))?;
    }
    // An alias taken through a barrel is the same class: its escape reaches
    // the call through the alias imported from the declaring module.
    let barrel_alias = TEST.replace(
        "test('decode'",
        "import { Codec as Alias } from '../src/api';\ntest('decode'",
    );
    let barrel = |test: &str| {
        with(
            cases(CLASS, test),
            "src/api.ts",
            "export { Codec } from './b';".to_owned(),
        )
    };
    assert_related("barrel-alias-stable", &barrel(&barrel_alias))?;
    assert_no_static_path(
        "barrel-alias-escape",
        &barrel(&barrel_alias.replace(
            "test('decode'",
            "beforeEach(() => Object.assign(Alias, { normalize: fake }));\ntest('decode'",
        )),
    )?;
    let wrong = cases(CLASS, &TEST.replace("../src/b", "../src/other"));
    assert_no_static_path(
        "same-class-other-module",
        &with(
            wrong,
            "src/other.ts",
            "export class Codec { static normalize(s: string) { return s; } }".to_owned(),
        ),
    )
}

#[test]
fn a_plain_export_does_not_continue_a_same_named_static_method_path() -> Result<(), String> {
    let module = format!("{CLASS}export function normalize(s: string) {{ return s; }}");
    assert_related("class-with-plain-namesake", &cases(&module, TEST))?;
    let test = TEST
        .replace(
            "{ Codec as C } from '../src/b'",
            "{ wrapped } from '../src/wrapper'",
        )
        .replace("C.normalize", "wrapped");
    let files = with(
        cases(&module, &test),
        "src/wrapper.ts",
        "import { normalize } from './b';\nexport function wrapped(s: string) { return normalize(s); }".to_owned(),
    );
    assert_no_static_path("plain-namesake-wrapper", &files)
}
