#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

fn expand(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source, SourceType::ts()).parse();
    assert!(ret.errors.is_empty(), "fixture must parse");
    expand_rethrow_wrappers(&ret.program.body, source)
}

const WRAPPER: &str = "function logged(fn: () => void): void {\n  try {\n    fn();\n  } catch (error) {\n    throw error;\n  }\n}\n";

#[test]
fn a_rethrow_only_wrapper_call_is_replaced_on_its_own_line() {
    let source =
        format!("{WRAPPER}test('t', () => {{\n  logged(() => assert.equal(f(3, 7), 21));\n}});\n");
    let expanded = expand(&source).unwrap_or_default();
    assert!(
        expanded.contains("\n  assert.equal(f(3, 7), 21);\n"),
        "{expanded}"
    );
    assert_eq!(expanded.lines().count(), source.lines().count());
}

#[test]
fn a_swallowing_or_transforming_wrapper_is_not_eligible() {
    let call = "test('t', () => {\n  logged(() => assert.equal(f(3, 7), 21));\n});\n";
    for wrapper in [
        "function logged(fn) {\n  try {\n    fn();\n  } catch {\n  }\n}\n",
        "function logged(fn) {\n  try {\n    fn();\n  } catch (error) {\n  }\n}\n",
        "function logged(fn) {\n  try {\n    fn();\n  } catch (error) {\n    throw new Error('x');\n  }\n}\n",
        "function logged(fn) {\n  try {\n    fn();\n  } catch (error) {\n    console.log(error);\n    throw error;\n  }\n}\n",
        "function logged(fn) {\n  try {\n    fn();\n  } catch (error) {\n    throw error;\n  } finally {\n    return;\n  }\n}\n",
        "function logged(fn) {\n  try {\n    fn();\n    other();\n  } catch (error) {\n    throw error;\n  }\n}\n",
        "async function logged(fn) {\n  try {\n    fn();\n  } catch (error) {\n    throw error;\n  }\n}\n",
        "function logged(fn, extra) {\n  try {\n    fn();\n  } catch (error) {\n    throw error;\n  }\n}\n",
    ] {
        assert!(expand(&format!("{wrapper}{call}")).is_none(), "{wrapper}");
    }
}

#[test]
fn a_call_in_any_other_shape_leaves_the_wrapper_unexpanded() {
    for call in [
        "const run = logged;",
        "logged(() => { assert.equal(f(3, 7), 21); });",
        "logged(() => assert.equal(f(3, 7), 21), 1);",
        "logged(async () => assert.equal(f(3, 7), 21));",
        "logged((x) => assert.equal(f(x, 7), 21));",
        "logged(() => assert.equal(f(3, 7), 21))(1);",
        "if (cond) logged(() => assert.equal(f(3, 7), 21));",
        "logged(() => assert.equal(f(3, 7), 21)); // note",
    ] {
        let source = format!("{WRAPPER}test('t', () => {{\n  {call}\n}});\n");
        assert!(expand(&source).is_none(), "{call}");
    }
}

#[test]
fn one_unreplaceable_mention_keeps_every_call_as_written() {
    let source = format!(
        "{WRAPPER}test('t', () => {{\n  logged(() => assert.equal(f(3, 7), 21));\n  const alias = logged;\n}});\n"
    );
    assert!(expand(&source).is_none());
}
