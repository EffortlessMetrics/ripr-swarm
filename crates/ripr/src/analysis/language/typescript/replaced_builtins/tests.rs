#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::may_replace_a_builtin;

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
    ] {
        assert!(!may_replace_a_builtin(source), "{source}");
    }
}
