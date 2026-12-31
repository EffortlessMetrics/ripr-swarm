#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

#[test]
fn what_follows_a_module_tells_which_member_is_read() {
    for whole in [
        "",
        " as any",
        " ?? {}",
        "!",
        " // all of it",
        " satisfies object",
        ")",
        ", z = 1",
        // Not named by the text.
        "()",
        "[key]",
        "?.()",
        ".other[key]",
        ".other[0]",
    ] {
        assert_eq!(member_after(whole), None, "{whole}");
    }
    for member in [
        ".other",
        "?.other",
        "!.other",
        "[\"other\"]",
        "?.['other']",
        ").other",
        " as any).other",
        " .other as Other",
        ".other ?? {}",
        ".other // note",
        ".other()",
        ".other(1, f(2)) as Other",
        ".a.other",
        ".a()?.other",
        ".a!.other",
    ] {
        assert_eq!(member_after(member), Some("other"), "{member}");
    }
}

#[test]
fn an_object_holds_another_function_only_when_the_file_says_so() {
    let another = |source: &str, object: &str, line: usize| {
        ModuleObjects::of(Path::new("m.ts"), source).hold_another(object, "run", line)
    };
    for source in [
        "export const api = { run: (x) => 2 };",
        "export const api = { run() { return 2; } };",
        "export const api = Object.freeze({ run: (x) => 2 });",
        "export const api = { ...base, run: (x) => 2 };",
        "export const api = { run: function run(x) { return x ? run(0) : 2; } };",
        "export const api = { run: (x) => 2 as ReturnType<typeof run> };",
        "export const api = { run: 2 };",
        "const two = () => 2;\nexport const api = { run: two };",
        "import { go } from './go';\nexport const api = { run: (x) => 2 };",
        "class Two { two() { return this.n; } }\nexport const api = { run: (x) => new Two().two() };",
        "export const api = () => ({ run: (x) => 2 });",
        "export function api() {\n  return { run: (x) => 2 };\n}",
        "module.exports = { api: { run: () => 2 } };",
        "exports.api = { run: () => 2 };",
        "exports.api = {};\nexports.api.run = () => 2;",
        "const tools = { run: () => 2 };\nexport { tools as api };",
    ] {
        assert!(another(source, "api", 9), "{source}");
    }
    let given = "export default { run: () => 2 };";
    assert!(another(given, "default", 9));
    assert!(another(
        "export default function make() { return { run: () => 2 }; }",
        "default",
        9
    ));
    for source in [
        "export const api = { run };",
        "export const api = { run: (x) => run(x) };",
        "export const api = { run(x) { return run(x); } };",
        "const go = (x) => run(x);\nexport const api = { run: go };",
        "const go = (x) => run(x);\nexport const api = { run: (x) => go(x) };",
        "class Go { static run(x) { return x; } }\nexport const api = { run: (x) => Go.run(x) };",
        "class Go { go(x) { return run(x); } }\nexport const api = { run: (x) => new Go().go(x) };",
        "export function api() {\n  const go = (x) => run(x);\n  return { run: (x) => go(x) };\n}",
        "const { go } = wrap({ run });\nexport const api = { run: (x) => go(x) };",
        "let go;\ngo = (x) => run(x);\nexport const api = { run: (x) => go(x) };",
        "export const api = { run: () => 2, ...base };",
        "export const api = { ...base, k: 1 };",
        "const base = { run };\nexport const api = base;",
        "export const api = Object.assign({}, { run });",
        "export const api = { run: imported };",
        "import * as self from './m';\nexport const api = { run: (x) => self['run'](x) };",
        "import * as self from './m';\nexport const api = { run: (x) => self[`run`](x) };",
        "import * as self from './m';\nexport const api = { run: (x) => self[key(x)](x) };",
        "import * as self from './m';\nconst go = (x) => Object.values(self)[0](x);\nexport const api = { run: go };",
        "import { go } from './go';\nexport const api = { run: (x) => go(x) };",
        "import go from './go';\nexport const api = { run: (x) => go(x) };",
        "export const api = { run: (x) => require('./m')['run'](x) };",
        "export const api = { run: async (x) => (await import('./m'))['run'](x) };",
        "export const api = { run: (x) => exports['run'](x) };",
        "export const api = { go: run, run(x) { return this.go(x); } };",
        "export const api = { get run() { return run; } };",
        "export const api = {};\napi.run = run;",
        "export let api = { run: () => 2 };\napi = { run };",
        "export const api = { a: 1 };",
        "export const other = { run: () => 2 };",
    ] {
        assert!(!another(source, "api", 9), "{source}");
    }
    // The changed function itself.
    let own = "export const api = {\n  run(x) {\n    return x;\n  },\n};";
    assert!(!another(own, "api", 2));
    assert!(another(own, "api", 9));
}
