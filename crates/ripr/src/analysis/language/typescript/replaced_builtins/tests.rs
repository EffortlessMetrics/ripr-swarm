#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{is_package_manager_file, may_replace_a_builtin};
use std::path::Path;

#[test]
fn a_write_to_a_builtin_is_seen() {
    for source in [
        "Math.floor = () => 0;",
        "Object.keys = () => [];",
        "Array.prototype.at = function () { return 1; };",
        "Array.prototype['at'] = other;",
        "(Array.prototype as any).at = other;",
        "(Object as any).keys = () => [];",
        "delete Array.prototype.at;",
        "Object.assign(Array.prototype, { at: other });",
        "Object.defineProperty(String.prototype, 'trim', { value: other });",
        "vi.spyOn(JSON, 'stringify').mockReturnValue('x');",
        "globalThis.parseInt = () => 1;",
        "(globalThis as any).parseInt = () => 1;",
        "globalThis.Object.keys = other;",
        "vi.stubGlobal('parseInt', () => 1);",
        "vi.stubGlobal('Map', Other);",
        "Object.defineProperty(globalThis, 'Map', { value: Other });",
        "expect.addEqualityTesters([same]);",
        "Object.assign(Object.create(null).constructor.prototype, other);",
        "Object.assign(Object.getPrototypeOf([]), { at: other });",
        "/* a global */ globalThis['Map'] = Other;",
        "const text = 'é'; globalThis.Map = Other;",
        "Math[name] = () => 0;",
        "(Math[name] as any) = () => 0;",
        "[Math[name]] = [other];",
        "for (Math[name] of others) run();",
        "delete Math[name];",
        "++Math[name];",
        "Object.assign(Math, others);",
        "vi.spyOn(Math, name).mockReturnValue(1);",
    ] {
        assert!(may_replace_a_builtin(source), "{source}");
    }
}

#[test]
fn a_read_of_a_builtin_replaces_nothing() {
    for source in [
        "const keys = Object.keys(value);",
        "const same = Object.keys(a).length === 1;",
        "const copy = Object.assign({}, value);",
        "const size: Array<number> = [];",
        "const slice = Array.prototype.slice.call(list);",
        "class Known extends Error {}",
        "if (value instanceof Map) {}",
        "const at = (Array.isArray(a)) => 1;",
        "// Object.keys = other",
        "const text = 'Object.keys = other';",
        "const width = window.innerWidth >= 3;",
        "options.Object.keys = 1;",
        "window.matchMedia = () => ({ matches: false });",
        "Object.defineProperty(window, 'matchMedia', { value: other });",
        "vi.stubGlobal('fetch', fake);",
        "const whole = globalThis.parseInt(text) === 3;",
        "const copy = Object.assign(Object.create(null), value);",
        "return Object.assign(Object.create(prototype(value)), value);",
        "Object.defineProperty(Object.create(null), 'size', { value: 1 });",
        "return Math[mode](Number(text));",
        "const round = up ? Math.ceil : Math[mode]",
        "reactify(Math[key] as any)(...args);",
        "function use<K extends keyof Math>(key: K) {}",
        "type Name = keyof typeof Math;",
        "// The default is the global `decodeURIComponent`.",
        "/** The global `Map`, unless one is given. */",
    ] {
        assert!(!may_replace_a_builtin(source), "{source}");
    }
}

#[test]
fn only_the_package_managers_own_files_are_passed_over() {
    assert!(is_package_manager_file(Path::new(
        ".yarn/releases/yarn-4.12.0.cjs"
    )));
    assert!(is_package_manager_file(Path::new(
        "packages/app/.yarn/plugins/x.cjs"
    )));
    for file in ["src/yarn.ts", "yarn/setup.ts", "test/.yarnrc/setup.ts"] {
        assert!(!is_package_manager_file(Path::new(file)), "{file}");
    }
}
