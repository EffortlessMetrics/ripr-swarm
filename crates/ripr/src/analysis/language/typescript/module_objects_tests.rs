#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

#[test]
fn what_follows_a_module_tells_what_is_read_of_it() {
    for whole in [
        "",
        " as any",
        " ?? {}",
        "!",
        " // all of it",
        " satisfies object",
        ")",
        ", z = 1",
    ] {
        assert_eq!(read_after(whole), Read::Whole, "{whole}");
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
    ] {
        assert_eq!(read_after(member), Read::Member("other"), "{member}");
    }
    for beyond in [
        ".a.b", "[key]", ".a().b", "()", ".a?.b", ".a[0]", ".a!.b", "?.()",
    ] {
        assert_eq!(read_after(beyond), Read::Beyond, "{beyond}");
    }
}

#[test]
fn an_object_holds_a_name_of_its_file_only_as_that_name() {
    let holds = |source: &str, object: &str| {
        parse_on_worker(Path::new("m.ts"), source, |file, source, allocator| {
            let kind = super::super::source_type_for(file);
            let parsed = oxc_parser::Parser::new(allocator, source, kind).parse();
            objects_of(&parsed.program)
        })
        .is_ok_and(|found| found.contains(&(object.to_string(), "run".to_string())))
    };
    for source in [
        "export const api = { run };",
        "export const api = { a: 1, run: run } as const;",
        "const api = Object.freeze({ run });\nexport { api };",
        "const tools = { run };\nexport { tools as api };",
        "module.exports = { api: { run } };",
        "exports.api = { run };",
        "export const api = { run: (x) => run(x) };",
        "export const api = { run(x) { return run(x); } };",
        "export const api: Api = {};\napi.run = run;",
        "export const api = () => ({ run });",
        "export function api() {\n  const a = 1;\n  return { a, run };\n}",
        "export let api: Api;\napi = { run };",
    ] {
        assert!(holds(source, "api"), "{source}");
    }
    assert!(holds("export default { run };", "default"));
    assert!(holds(
        "const api = { run };\nexport default api;",
        "default"
    ));
    for source in [
        "export const api = { run: (x) => 2 };",
        "export const api = { run() { return 2; } };",
        "export const api = { run: other };",
        "export const api = { run: function run(x) { return x ? run(0) : 2; } };",
        "export const api = { ran: run };",
        "export const other = { run };",
    ] {
        assert!(!holds(source, "api"), "{source}");
    }
}
