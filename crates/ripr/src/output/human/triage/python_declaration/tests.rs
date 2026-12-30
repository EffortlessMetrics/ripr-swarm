#![cfg(not(ripr_lib_test_skip = "output"))]
use super::is_python_declaration;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, LanguageId, LanguageStatus, SourceLocation};
use crate::output::human::triage::select_human_triage;
use crate::output::human::triage::tests::{test_finding, test_output};

fn python(line: usize, owner_kind: &str, expression: &str) -> Finding {
    let mut finding = test_finding(&format!("finding:{line}"));
    finding.probe.location = SourceLocation::new("app/core.py", line, 1);
    finding.probe.expression = expression.to_string();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.evidence = vec![format!("owner_kind: {owner_kind}")];
    finding
}

fn selected(findings: Vec<Finding>) -> Option<usize> {
    let output = test_output(findings);
    select_human_triage(&output, &RiprConfig::default())
        .selected
        .map(|finding| finding.probe.location.line)
}

const DECLARATIONS: [(&str, &str); 17] = [
    ("module_function", "from app.limits import limit, limit_all"),
    ("class", "class Conf(Base):"),
    ("class", "    key: str"),
    ("method", "    def validate(self, attrs):"),
    ("function", "async def load(key):"),
    ("function", "    @wraps(inner)"),
    ("module_function", "about = {"),
    ("method", "        ) as customer:"),
    ("method", "        ) as self.out,  # note"),
    ("method", "        ) as customer"),
    (
        "function",
        "def load(key, sep=\":\", kinds={1: 2}) -> dict:  # note",
    ),
    ("function", "def load("),
    ("function", ") -> dict[str, int]:"),
    ("function", "    ):"),
    ("function", "    ),"),
    ("function", "    )"),
    ("function", "    from app.limits import ("),
];

#[test]
fn start_here_names_code_before_a_declaration_above_it() {
    for (owner_kind, expression) in DECLARATIONS {
        let declaration = python(1, owner_kind, expression);
        assert!(is_python_declaration(&declaration), "{expression}");

        let code = python(9, "function", "    if not key:");
        assert_eq!(selected(vec![declaration, code]), Some(9), "{expression}");
    }
}

#[test]
fn a_parameter_line_comes_after_the_code_that_uses_it() {
    for expression in [
        "        cert: CertTypes | None = None,",
        "    func: object, *, legacy_noself: bool = False",
        "    *names: str,",
        "    sep: str = \", (\",  # note",
        "    options: dict[str, int],",
        // The first and the last line of an annotation that spans lines.
        "        pre_load: (",
        "        names: dict[  # note",
        "        ) = None,",
        "        ] = {},  # note",
    ] {
        let parameter = python(2, "function", expression);
        assert!(is_python_declaration(&parameter), "{expression}");

        let body = python(9, "method", "            cert=cert,");
        assert_eq!(selected(vec![parameter, body]), Some(9), "{expression}");
    }
}

#[test]
fn code_inside_a_function_keeps_line_order() {
    for expression in [
        "    default = load(key)",
        "    classes = classify(key)",
        "    return important",
        "    raise ValueError(key)",
        // Not a parameter: a call argument, an annotated assignment, a header
        // of a block and an entry of a dictionary.
        "        cert=cert,",
        "    total: int = add(1, 2)",
        "    total: int = add(",
        "    ) = pair",
        "    ) = first, second",
        "    pair: list[int] = [1, 2]",
        "    else: return a, b",
        "        lambda: self.value,",
        "        \"key\": value,",
        "    note: str = \"a, b\"",
        "    size: int = 1  # one, two",
        // A body, or a part of the value, on the same line (#21952).
        "def add(x): return x + 1",
        "def add(x, sep=\":\") -> int: return x + 1  # note",
        "    ) + 2",
        "    ][:11]",
        "    ) > 2:",
        "    ).strip()",
        "    ) from error",
        "    from error",
        "    from users where age > 18",
        "    ) as out: return 2",
        "    ) as out, open(\"b\") as log:",
    ] {
        let first = python(2, "function", expression);
        assert!(!is_python_declaration(&first), "{expression}");

        let second = python(9, "method", "        if not key:");
        assert_eq!(selected(vec![second, first]), Some(2), "{expression}");
    }
}

#[test]
fn a_declaration_still_leads_a_lower_class_and_can_stand_alone() {
    let declaration = || python(1, "class", "class Conf(Base):");
    let mut unknown = python(9, "function", "    if not key:");
    unknown.class = ExposureClass::StaticUnknown;

    assert_eq!(selected(vec![unknown, declaration()]), Some(1));
    assert_eq!(selected(vec![declaration()]), Some(1));
}

#[test]
fn another_language_is_not_read_as_python() {
    let mut finding = python(1, "class", "class Conf {}");
    finding.language = Some(LanguageId::TypeScript);

    assert!(!is_python_declaration(&finding));
}
