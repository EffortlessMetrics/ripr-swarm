#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! What a spy whose member is a variable may replace (#22418).

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_parser::Parser;

use super::super::super::source_type_for;
use super::members_replaced_by_variable_name;

const CART: &str = "import { vi } from 'vitest';\nimport { Cart } from './cart';\nimport { Repo } from './repo';\nconst c = new Cart();\nconst repo = new Repo();\n";

fn replaced(source: &str) -> Vec<String> {
    let allocator = Allocator::default();
    let file = Path::new("cart.test.ts");
    let parsed = Parser::new(&allocator, source, source_type_for(file)).parse();
    assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
    members_replaced_by_variable_name(&parsed.program, source)
}

#[test]
fn a_variable_member_names_the_class_and_the_members_the_file_shows() {
    for (code, wanted) in [
        ("vi.spyOn(c, name).mockReturnValue(1);", vec!["*@Cart"]),
        ("vi.spyOn(make(), name).mockReturnValue(1);", vec!["*@*"]),
        (
            "for (const name of ['load', 'save'] as const) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["load@Repo", "save@Repo"],
        ),
        (
            "['load', 'save'].forEach((name) => { vi.spyOn(repo, name).mockReturnValue(1); });",
            vec!["load@Repo", "save@Repo"],
        ),
        (
            "const name = 'apply';\nvi.spyOn(Cart.prototype, name).mockReturnValue(1);",
            vec!["apply@Cart"],
        ),
        (
            "vi.spyOn(c, 'apply' as any).mockReturnValue(1);",
            vec!["apply@Cart"],
        ),
        // A constant of the file holds the list.
        (
            "const LEVELS = ['load', 'save'];\nfor (const name of LEVELS) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["load@Repo", "save@Repo"],
        ),
        (
            "const LEVELS = ['load'] as const;\nLEVELS.forEach((name) => { vi.spyOn(make(), name).mockReturnValue(1); });",
            vec!["load@*"],
        ),
        (
            "['load'].map((name) => vi.spyOn(repo, name).mockReturnValue(1));",
            vec!["load@Repo"],
        ),
        // Something else may add to it, or it holds more than text.
        (
            "const LEVELS = ['load'];\nLEVELS.push(other);\nfor (const name of LEVELS) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["*@Repo"],
        ),
        (
            "const LEVELS = ['load'];\nfill(LEVELS);\nfor (const name of LEVELS) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["*@Repo"],
        ),
        (
            "const LEVELS = ['load', other];\nfor (const name of LEVELS) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["*@Repo"],
        ),
        (
            "let LEVELS = ['load'];\nLEVELS = names;\nfor (const name of LEVELS) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["*@Repo"],
        ),
        // The list is not all text, or the name has a second declaration.
        (
            "for (const name of ['load', other]) vi.spyOn(repo, name).mockReturnValue(1);",
            vec!["*@Repo"],
        ),
        (
            "for (const name of ['load']) vi.spyOn(repo, name).mockReturnValue(1);\nfor (const name of names) use(name);",
            vec!["*@Repo"],
        ),
        // A spy that a reset empties returns nothing.
        (
            "for (const name of ['apply']) vi.spyOn(c, name);\nvi.resetAllMocks();",
            vec!["apply@Cart"],
        ),
        (
            "vi./* gap */ spyOn (c, name).mockReturnValue(1);",
            vec!["*@Cart"],
        ),
    ] {
        assert_eq!(replaced(&format!("{CART}{code}\n")), wanted, "{code}");
    }
}

#[test]
fn a_spy_that_runs_the_method_or_stands_on_no_class_replaces_nothing() {
    for code in [
        "for (const name of ['apply']) vi.spyOn(c, name);",
        "for (const name of ['log', 'warn']) vi.spyOn(console, name).mockImplementation(() => {});",
        "vi.spyOn(console, name).mockImplementation(() => {});\nvi.resetAllMocks();",
        "vi.spyOn(c, 'apply').mockReturnValue(1);",
    ] {
        assert_eq!(
            replaced(&format!("{CART}{code}\n")),
            Vec::<String>::new(),
            "{code}"
        );
    }
}

#[test]
fn a_runner_under_another_name_is_the_same_runner() {
    for (import, runner) in [
        ("import { vi as v } from 'vitest';", "v"),
        ("import * as vitest from 'vitest';", "vitest.vi"),
        ("import { jest as j } from '@jest/globals';", "j"),
    ] {
        let tail = "import { Cart } from './cart';\nconst c = new Cart();";
        // An import may stand below the call.
        for code in [
            format!("{import}\n{tail}\n{runner}.spyOn(c, name).mockReturnValue(1);\n"),
            format!("{tail}\n{runner}.spyOn(c, name).mockReturnValue(1);\n{import}\n"),
        ] {
            assert_eq!(replaced(&code), ["*@Cart"], "{code}");
        }
        let kept = format!("{import}\n{tail}\n{runner}.spyOn(c, name);\n");
        assert_eq!(replaced(&kept), Vec::<String>::new(), "{kept}");
    }
}

#[test]
fn a_class_that_require_gives_is_that_class() {
    let head = "const { it, mock } = require('node:test');\nconst { Cart, Log, log } = require('./cart');\n";
    let spy = "for (const name of names) mock.method(g, name, fake);\n";
    for (object, wanted) in [
        ("const g = new Log();\n", "*@Log"),
        ("const g = new Cart();\n", "*@Cart"),
        // What `log` is stands in the other file.
        ("const g = log;\n", "*@*"),
    ] {
        assert_eq!(
            replaced(&format!("{head}{object}{spy}")),
            [wanted],
            "{object}"
        );
    }
}
