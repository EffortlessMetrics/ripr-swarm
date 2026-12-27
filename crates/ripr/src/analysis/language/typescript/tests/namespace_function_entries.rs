//! Qualified function owners and their bounded outbound edges (#18443).

use super::*;

const NS: &str = "import { decodeThing } from './a';\nexport namespace Codec {\n  export function normalize(s: string): string;\n  export function normalize(s: string): string {\n    return decodeThing(s);\n  }\n}\nexport type Codec = string;\n";
const TEST: &str = "import { expect, test } from 'vitest';\nimport { Codec as C } from '../src/index';\ntest('decodes', () => {\n  expect(C.normalize('a%252Fb')).toBe('a/b');\n});\n";

fn namespace_files(namespace: &str, test: &str) -> Files<'static> {
    let files = with(base(), "src/b.ts", namespace.to_owned());
    let files = with(
        files,
        "src/index.ts",
        "export { Codec } from './b';\n".to_owned(),
    );
    with(files, "tests/b.test.ts", test.to_owned())
}

#[test]
fn an_exported_namespace_function_owns_its_body_and_reaches_the_imported_helper()
-> Result<(), String> {
    let files = namespace_files(NS, TEST);
    let direct = finding_at(
        "namespace-body",
        &files,
        "src/b.ts",
        "    return decodeThing(s);",
        "Codec.normalize",
    )?;
    assert_eq!(direct.related_tests.len(), 1);
    let sibling = TEST.to_owned()
        + "test('lookalike', () => { expect(other./* field */ C.normalize('x')).toBe('x'); });\n";
    let helper = finding("namespace-sibling-root", &namespace_files(NS, &sibling))?;
    assert_eq!(helper.related_tests.len(), 1);
    assert_related(
        "namespace-generic-call",
        &namespace_files(
            &NS.replace("function normalize(", "function normalize<T>("),
            &TEST.replace("C.normalize(", "C . normalize<string> ("),
        ),
    )?;
    assert_related("namespace-helper-barrel", &files)?;
    let alias = NS.to_owned() + "export const alias = Codec.normalize;\n";
    let test = TEST.to_owned() + "test('identity', () => { expect(1).toBe(C.normalize); });\n";
    assert_related(
        "namespace-passive-member-read",
        &namespace_files(&alias, &test),
    )?;
    assert_related(
        "namespace-helper-direct",
        &namespace_files(NS, &TEST.replace("../src/index", "../src/b")),
    )?;
    Ok(())
}

#[test]
fn unsupported_namespaces_and_unbound_calls_do_not_relate_the_helper() -> Result<(), String> {
    for (label, namespace, test) in [
        (
            "namespace-local-function",
            NS.replace(
                "return decodeThing(s)",
                "function /* local */ decodeThing(p: string) { return p; } return decodeThing(s)",
            ),
            TEST.to_owned(),
        ),
        (
            "namespace-local-generator",
            NS.replace(
                "return decodeThing(s)",
                "function* decodeThing(p: string) { yield p; } return decodeThing(s)",
            ),
            TEST.to_owned(),
        ),
        (
            "type-only",
            NS.to_owned(),
            TEST.replace("import { Codec", "import type { Codec"),
        ),
        (
            "ambient",
            "export declare namespace Codec { export function normalize(s: string): string; }"
                .to_owned(),
            TEST.to_owned(),
        ),
        (
            "nested",
            NS.replace(
                "export namespace Codec {",
                "export namespace Outer { export namespace Codec {",
            ) + "}",
            TEST.replace("import { Codec as C }", "import { Outer }")
                .replace("C.normalize", "Outer.Codec.normalize"),
        ),
        (
            "private",
            NS.replace("export function normalize", "function normalize"),
            TEST.to_owned(),
        ),
        (
            "shadowed",
            NS.to_owned(),
            TEST.replace(
                "  expect",
                "  const C = { normalize: () => 'a/b' };\n  expect",
            ),
        ),
        (
            "string-named-export",
            NS.to_owned()
                + "export { fake as 'Codec.normalize' }; function fake(s: string) { return s; }\n",
            TEST.replace(
                "import { Codec as C } from '../src/index';",
                "import { 'Codec.normalize' as normalize } from '../src/b';",
            )
            .replace("C.normalize", "normalize"),
        ),
        (
            "escaped-test",
            NS.to_owned(),
            TEST.replace(
                "  expect",
                "  Object.assign(C, { normalize: () => 'a/b' });\n  expect",
            ),
        ),
        (
            "escaped-source",
            NS.to_owned() + "const escaped = Codec;\n",
            TEST.to_owned(),
        ),
        (
            "default-receiver",
            NS.replace(
                "export namespace Codec {",
                "export namespace Codec { export function receiver(x = this) { return x; }",
            ),
            TEST.replace(
                "  expect",
                "  C.receiver().normalize = () => 'a/b';\n  expect",
            ),
        ),
        (
            "generator",
            NS.replace("export function normalize(s: string): string;\n", "")
                .replace("export function normalize", "export function* normalize"),
            TEST.to_owned(),
        ),
        (
            "escaped-this",
            NS.replace(
                "return decodeThing(s);",
                "this.normalize = () => s; return decodeThing(s);",
            ),
            TEST.to_owned(),
        ),
        (
            "inherited",
            NS.to_owned(),
            TEST.replace(
                "  expect",
                "  C.valueOf().normalize = () => 'a/b';\n  expect",
            ),
        ),
        (
            "computed",
            NS.to_owned(),
            TEST.replace("C.normalize", "C['normalize']"),
        ),
        (
            "merged",
            NS.to_owned() + "export namespace Codec { export function other() {} }\n",
            TEST.to_owned(),
        ),
        (
            "sibling-mock",
            NS.to_owned(),
            TEST.to_owned() + "vi.mock('../src/b');\n",
        ),
        (
            "replaced",
            NS.to_owned(),
            TEST.replace("  expect", "  C.normalize = () => 'a/b';\n  expect"),
        ),
    ] {
        assert_no_static_path(label, &namespace_files(&namespace, &test))?;
    }
    // Two aliases of one exported namespace share its object, whether both
    // come from one import or one comes through the barrel: a member replaced
    // through either means the call through the other never runs the helper.
    let same_import = TEST.replace("{ Codec as C }", "{ Codec as C, Codec as M }");
    let split_import = TEST.replace(
        "test('decodes'",
        "import { Codec as M } from '../src/b';\ntest('decodes'",
    );
    for (label, test) in [("same-import", same_import), ("barrel-split", split_import)] {
        assert_related(
            &format!("namespace-alias-stable-{label}"),
            &namespace_files(NS, &test),
        )?;
        let replaced = test.replace(
            "  expect",
            "  (M as any).normalize = () => 'a/b';\n  expect",
        );
        assert_no_static_path(
            &format!("namespace-alias-replaced-{label}"),
            &namespace_files(NS, &replaced),
        )?;
    }
    Ok(())
}
