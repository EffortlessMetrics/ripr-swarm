//! A word of a mocking API in a comment or a title replaces nothing (#23437).

use super::super::tests_extract::{MEMBER_REPLACEMENT_ANY, member_replacement_names};

fn replaces_every_name(source: &str) -> bool {
    member_replacement_names(source)
        .iter()
        .any(|name| name == MEMBER_REPLACEMENT_ANY)
}

#[test]
fn prose_about_mocks_replaces_no_member() {
    for source in [
        "// Create a mock logger that captures all calls\nrun();\n",
        "/* a mock\n * and a spyOn */\nrun();\n",
        "test('reads through a mock', () => { run(); });\n",
        "test(`a mock and ${count}`, () => { run(); });\n",
        "import { rows } from './mock';\nrun(rows);\n",
        "const name = \"日\"; // the mock of 日\n",
    ] {
        assert!(!replaces_every_name(source), "{source}");
    }
}

#[test]
fn a_mention_that_may_be_the_api_still_replaces_every_name() {
    for source in [
        "vi['mock'];\n",
        "const fake = vi.spyOn;\nfake(cart, 'total');\n",
        "import { mock } from \"bun:test\";\n",
        "import tool from 'simple-mock';\n",
        "test(`a ${mock} title`, () => {});\n",
        "// a mock\nconst swap = jest.mock;\n",
    ] {
        assert!(replaces_every_name(source), "{source}");
    }
}
