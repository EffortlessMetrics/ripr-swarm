//! #19024: direct tests of the closed `omitted_default_flow` grammar.

use super::omitted_default_flow::default_reaches_result;

const LINE: &str = "  const lowercase = options.lowercase ?? true;";

fn params() -> Vec<String> {
    vec!["text".to_string(), "options".to_string()]
}

fn const_owner(header: &str, tail: &str) -> String {
    format!("{header} {{\n{LINE}\n{tail}}}\n")
}

fn plain(tail: &str) -> String {
    const_owner(
        "export function slugify(text: string, options: Opts = {}): string",
        tail,
    )
}

fn reaches(owner: &str, line: &str) -> bool {
    default_reaches_result(owner, line, &params())
}

#[test]
fn admits_the_three_closed_expression_forms() {
    for tail in [
        "  return lowercase;\n",
        "  return lowercase ? text.toLowerCase() : text;\n",
        "  return !lowercase ? \"a\" : \"b\";\n",
        "  const words = text.split(\" \");\n  return lowercase ? words.join(\"-\") : text;\n",
        "  return lowercase\n    ? \"a\"\n    : \"b\";\n",
    ] {
        assert!(reaches(&plain(tail), LINE), "{tail}");
    }
}

#[test]
fn refuses_expressions_outside_the_closed_forms() {
    for tail in [
        "  return ignore(lowercase, text);\n",
        "  return text + (lowercase ? \"\" : \"z\");\n",
        "  return text + { lowercase }.x;\n",
        "  return text as unknown as typeof lowercase & string;\n",
        "  return text + void lowercase;\n",
        "  return typeof lowercase === \"boolean\" ? \"a\" : \"b\";\n",
        "  return lowercase && text;\n",
        "  return lowercase || text;\n",
        "  return lowercase ?? text;\n",
        "  return lowercase?.valueOf();\n",
        "  return lowercase.toString();\n",
        "  return lowercase + text;\n",
        "  return lowercase, text;\n",
        "  return lowercase ? \"a\" : \"b\", text;\n",
        "  return lowercase ? \"a\" ;\n",
        "  return !lowercase;\n",
        "  return !!lowercase ? \"a\" : \"b\";\n",
        "  return (lowercase) ? \"a\" : \"b\";\n",
        "  return `${lowercase}`;\n",
        "  return [lowercase];\n",
        "  return text ? lowercase : \"b\";\n",
        "  return lowercase\n  foo();\n",
    ] {
        assert!(!reaches(&plain(tail), LINE), "{tail}");
    }
}

#[test]
fn refuses_a_return_that_is_not_a_statement_of_its_own() {
    for tail in [
        "  return\n  lowercase ? \"a\" : \"b\";\n",
        "  return /* c */\n  lowercase ? \"a\" : \"b\";\n",
        "  if (text.length < 0) return lowercase ? \"a\" : \"b\";\n  return text;\n",
        "  for (const c of text) return lowercase ? \"a\" : \"b\";\n  return text;\n",
        "  while (text) return lowercase ? \"a\" : \"b\";\n  return text;\n",
        "  if (text) return text;\n  else return lowercase ? \"a\" : \"b\";\n",
        "  if (text) { return text; }\n  return lowercase ? \"a\" : \"b\";\n",
        "  outer: return lowercase ? \"a\" : \"b\";\n",
        "  do return lowercase ? \"a\" : \"b\"; while (false);\n",
    ] {
        assert!(!reaches(&plain(tail), LINE), "{tail}");
    }
    // A statement after a closed block is still its own statement.
    assert!(reaches(
        &plain(
            "  if (text.length < 0) {\n    console.log(text);\n  }\n  return lowercase ? \"a\" : \"b\";\n"
        ),
        LINE
    ));
}

#[test]
fn refuses_async_and_generator_owners() {
    let tail = "  return lowercase ? \"a\" : \"b\";\n";
    for header in [
        "export async function slugify(text: string, options: Opts = {}): Promise<string>",
        "export function* slugify(text: string, options: Opts = {})",
        "export function *slugify(text: string, options: Opts = {})",
        "export const slugify = async (text: string, options: Opts = {}) =>",
        "async slugify(text: string, options: Opts = {})",
        "*slugify(text: string, options: Opts = {})",
    ] {
        assert!(!reaches(&const_owner(header, tail), LINE), "{header}");
    }
    assert!(reaches(
        &const_owner(
            "export function slugify(text: string, options: Opts = {}): string",
            tail
        ),
        LINE
    ));
    for tail in [
        "  yield 1;\n  return lowercase ? \"a\" : \"b\";\n",
        "  await go();\n  return lowercase ? \"a\" : \"b\";\n",
    ] {
        assert!(!reaches(&plain(tail), LINE), "{tail}");
    }
}

#[test]
fn direct_return_must_be_the_whole_first_statement_level_return() {
    let line = "  return options.lowercase ?? true;";
    let owner = |header: &str, before: &str| format!("{header} {{\n{before}{line}\n}}\n");
    let plain_header = "export function slugify(text: string, options: Opts = {}): string";
    assert!(reaches(&owner(plain_header, ""), line));
    assert!(reaches(&owner(plain_header, "  const x = 1;\n"), line));
    assert!(!reaches(&owner(plain_header, "  if (text) "), line));
    assert!(!reaches(
        &owner(plain_header, "  if (text) return 1;\n  else "),
        line
    ));
    assert!(!reaches(&owner(plain_header, "  for (;;) "), line));
    assert!(!reaches(&owner(plain_header, "  return 1;\n"), line));
    assert!(!reaches(
        &owner("export async function slugify(options: Opts = {})", ""),
        line
    ));
    assert!(!reaches(
        &owner("export function* slugify(options: Opts = {})", ""),
        line
    ));
    assert!(!reaches(
        &format!("{plain_header} {{\n  return options.lowercase ?? true\n    + \"x\";\n}}\n"),
        line
    ));
}
