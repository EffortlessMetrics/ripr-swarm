//! #22417: a test that takes the class from a function of its own file relates
//! to the methods it calls, as if it had written `new Users(..)` itself.

use super::*;

const CHANGED: &str = "    return amount * 2;";
const OWNER: &str = "export class Users {\n  constructor(private readonly repo: unknown) {}\n  save(amount: number): number {\n    return amount * 2;\n  }\n}\n";
const CHECK: &str = "expect(users.save(4)).toBe(8);";

/// The finding for `save`, where the test file declares `helper` and its one
/// test runs `body`.
fn save_finding(label: &str, helper: &str, body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/users.ts"), OWNER)?;
    ts_write_file(
        &root.join("test/users.test.ts"),
        &format!(
            "import {{ beforeEach, describe, expect, it, vi }} from 'vitest';\nimport {{ Users }} from '../src/users';\nconst repo = {{}};\n{helper}\ndescribe('users', () => {{\n{body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/users.ts", &[(4, CHANGED)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found.ok_or_else(|| format!("{label}: expected a finding for `save`"))
}

fn case(statements: &str) -> String {
    format!("  it('saves', async () => {{\n    {statements}\n    {CHECK}\n  }});")
}

const SETUP: &str =
    "function setup() {\n  const users = new Users(repo);\n  return { users, repo };\n}";

#[test]
fn a_class_built_by_a_function_of_the_test_file_relates_its_methods() -> Result<(), String> {
    let hook = format!(
        "  let users: Users;\n  beforeEach(() => {{\n    users = makeUsers();\n  }});\n{}",
        case("")
    );
    let suite = format!("  const {{ users }} = setup();\n{}", case(""));
    let make = "function makeUsers() {\n  return new Users(repo);\n}";
    for (label, helper, body) in [
        ("helper-function", make, case("const users = makeUsers();")),
        (
            "helper-arrow",
            "const makeUsers = (store = repo) => new Users(store);",
            case("const users = makeUsers();"),
        ),
        (
            "helper-const",
            "const makeUsers = function () {\n  const made = new Users(repo);\n  return made;\n};",
            case("const users = makeUsers();"),
        ),
        ("helper-object", SETUP, case("const { users } = setup();")),
        (
            "helper-object-inline",
            "const setup = () => ({ sut: new Users(repo), log: [] });",
            case("const { sut: users } = setup();"),
        ),
        (
            "helper-member-read",
            "function setup() {\n  const users = new Users(repo);\n  users.save(1);\n  const save = users.save;\n  return { users, save };\n}",
            case("const { users } = setup();"),
        ),
        (
            "helper-async",
            "async function setup() {\n  return { users: new Users(repo) };\n}",
            case("const { users } = await setup();"),
        ),
        ("helper-hook", make, hook),
        ("helper-suite", SETUP, suite.clone()),
        (
            "helper-suite-key",
            "const setup = () => ({ users: new Users(repo) });",
            suite,
        ),
    ] {
        let finding = save_finding(label, helper, &body)?;
        assert_eq!(finding.related_tests.len(), 1, "{label}: {finding:?}");
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_helper_that_may_give_something_else_relates_nothing() -> Result<(), String> {
    let taken = case("const { users } = setup();");
    let made = case("const users = makeUsers();");
    for (label, helper, body) in [
        (
            "helper-two-returns",
            "function makeUsers(fake?: any) {\n  if (fake) {\n    return fake;\n  }\n  return new Users(repo);\n}",
            made.clone(),
        ),
        (
            "helper-parameter",
            "function makeUsers(users = new Users(repo)) {\n  return users;\n}",
            made.clone(),
        ),
        (
            "helper-literal",
            "function makeUsers() {\n  return { save: () => 8 } as unknown as Users;\n}",
            made.clone(),
        ),
        (
            "helper-mock",
            "function makeUsers() {\n  return vi.mocked(new Users(repo));\n}",
            made.clone(),
        ),
        (
            "helper-let",
            "function setup() {\n  let users: any = new Users(repo);\n  users = { save: () => 8 };\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-spread",
            "const setup = (over: any = {}) => ({ users: new Users(repo), ...over });",
            taken.clone(),
        ),
        (
            "helper-other-key",
            "const setup = () => ({ users: { save: () => 8 }, real: new Users(repo) });",
            taken.clone(),
        ),
        (
            "helper-replaced",
            "function setup() {\n  const users = new Users(repo);\n  users.save = () => 8;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-suite",
            "function setup() {\n  const users = new Users(repo);\n  users.save = () => 8;\n  return { users };\n}",
            format!("  const {{ users }} = setup();\n{}", case("")),
        ),
        (
            "helper-replaced-computed",
            "function setup() {\n  const users = new Users(repo);\n  users['save'] = () => 8;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-define",
            "function setup() {\n  const users = new Users(repo);\n  Object.defineProperty(users, 'save', { value: () => 8 });\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-loop",
            "function setup() {\n  const users = new Users(repo);\n  for (const k of ['save']) (users as any)[k] = () => 8;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-deleted",
            "function setup() {\n  const users = new Users(repo);\n  delete (users as any).save;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-asserted",
            "function setup() {\n  const users = new Users(repo);\n  (users as any).save = () => 8;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-replaced-alias",
            "function setup() {\n  const users = new Users(repo);\n  const same = users;\n  same.save = () => 8;\n  return { users };\n}",
            taken.clone(),
        ),
        (
            "helper-async-unawaited",
            "async function makeUsers(): Promise<any> {\n  return new Users(repo);\n}",
            made.clone(),
        ),
        (
            "helper-own-class",
            "function makeUsers() {\n  class Users {\n    save() {\n      return 8;\n    }\n  }\n  return new Users();\n}",
            made.clone(),
        ),
        (
            "helper-default",
            SETUP,
            case("const { users = { save: () => 8 } } = setup();"),
        ),
        (
            "helper-rebound",
            SETUP,
            case("let { users } = setup();\n    users = { save: () => 8 } as any;"),
        ),
        (
            "helper-shadowed",
            "function makeUsers() {\n  return new Users(repo);\n}",
            case("const makeUsers = () => ({ save: () => 8 });\n    const users = makeUsers();"),
        ),
        (
            "helper-module-mocked",
            "vi.mock('../src/users');\nfunction makeUsers() {\n  return new Users(repo);\n}",
            made,
        ),
    ] {
        let finding = save_finding(label, helper, &body)?;
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    Ok(())
}
