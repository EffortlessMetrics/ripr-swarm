#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::replaces_loads;
use crate::analysis::language::typescript::ts_mask_literals_and_comments;

fn read(source: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    assert_eq!(code.len(), source.len(), "{source}");
    replaces_loads(source, &code)
}

#[test]
fn a_replaced_loader_may_answer_any_module() {
    for source in [
        "Module._load = () => fake;",
        "require('module')._load = function (id) { return fake; };",
        "Module._resolveFilename = (id) => './fake.js';",
        "const load = Module._load;\nModule._load = function (id) { if (id === './lib') { return fake; } return load(id); };",
        "const load = Module._load;\nModule._load = function (id) { if (id.endsWith('lib')) return fake; return load(id); };",
        "const load = Module._load;\nModule._load = function (id) { return wrap(load(id)); };",
        "const load = () => fake;\nModule._load = load;",
        "sinon.stub(Module, '_load').returns(fake);",
        "mock.method(Module, '_load', () => fake);",
        "jest.spyOn(Module, \"_load\").mockImplementation(() => fake);",
    ] {
        assert!(read(source), "{source}");
    }
}

#[test]
fn a_loader_that_hands_modules_on_replaces_nothing() {
    for source in [
        "const load = Module._load;\nModule._load = function (id) {\n  if (id === 'vscode') return fake;\n  return load.apply(this, arguments);\n};\nModule._load = load;",
        "const load = Module._load;\nModule._load = (id, parent, main) => {\n  if (id === 'vscode' || id === '@x/y') { return { a: 1 }; }\n  return load(id, parent, main);\n};",
        "const real = Module._resolveFilename;\nModule._resolveFilename = function (request, ...rest) { return real.call(this, request, ...rest); };",
        "const load = Module._load;",
        "if (Module._load === load) {}",
        "// Module._load = fake;",
        "const note = 'Module._load = fake';",
        "jest.spyOn(Module, '_load');",
        "this_load = fake;",
    ] {
        assert!(!read(source), "{source}");
    }
}
