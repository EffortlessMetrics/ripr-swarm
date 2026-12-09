use std::collections::BTreeMap;

use super::{
    GoAdapter,
    declarations::{self, FileResult, Kind},
    imports::{ProjectFile, Target},
    parser,
    role::{self, GoFileRole, SourceInput},
};
use crate::analysis::go_package::{self, Input, Ownership, PackageFacts, PackageId};

fn packages<'a>(file: &'a str, source: &'a str) -> Result<PackageFacts<'a>, String> {
    let header = parser::file_header(source, &|| false)
        .map_err(|e| format!("{e:?}"))?
        .ok_or("fixture missing package")?;
    let files = BTreeMap::from([
        (
            "go.mod",
            Input::File(Some(b"module example.org/registration\n")),
        ),
        ("p.go", Input::Source(b"package p\n", Some(8..9))),
        (
            file,
            Input::Source(source.as_bytes(), Some(header.package_span)),
        ),
    ]);
    go_package::resolve(&files, "test-declarations/1", 8, 20000).map_err(|e| format!("{e:?}"))
}

fn discover<'a>(file: &'a str, source: &'a str) -> Result<FileResult, String> {
    let packages = packages(file, source)?;
    let Ownership::Module(package) = &packages.sources[file].ownership else {
        return Err("missing fixture package".into());
    };
    let project = ProjectFile {
        file,
        package,
        captured_source: source,
        revision: &packages.currentness,
    };
    let imports = GoAdapter::imports(
        file,
        Some(project),
        source,
        |_| Target::<PackageId<'_>>::External,
        || false,
    )
    .map_err(|e| format!("{e:?}"))?;
    let tree = parser::bounded_tree(source, || false).map_err(|e| format!("{e:?}"))?;
    let path = std::path::Path::new(file);
    let role = match role::observe_input(path, SourceInput::Complete(source), || false, true) {
        Ok(header) => role::package_role(
            path,
            header.package,
            packages.sources[file].ordinary_package,
        ),
        Err(fact) => fact,
    };
    declarations::discover(
        declarations::FileSyntax {
            path: file,
            source,
            root: tree.root_node(),
            role: role.role,
        },
        &packages,
        &imports,
        || false,
    )
    .map_err(|e| format!("{e:?}"))
}

#[test]
fn exact_aliased_testing_declarations_keep_names_kinds_spans_and_packages() -> Result<(), String> {
    for (package, role) in [
        ("p", GoFileRole::SamePackageTest),
        ("p_test", GoFileRole::ExternalTest),
    ] {
        let source = format!(
            r#"package {package}
import tt "testing"
func Test(*tt.T) {{}}
func Test9(t *tt.T) {{}}
func TestΩ(t *tt.T) {{}}
func Testª(t *tt.T) {{}}
func Testlower(*tt.T) {{}}
func Testé(*tt.T) {{}}
func TestWrong(*tt.F) {{}}
func BenchmarkCase(b *tt.B) {{}}
func FuzzCase(f *tt.F) {{}}
func TestMain(m *tt.M) {{}}
func TestTwo(x, y *tt.T) {{}}
func TestResult(t *tt.T) int {{return 1}}
func TestGeneric[A any](t *tt.T) {{}}
func TestVariadic(t ...*tt.T) {{}}
func TestValue(t tt.T) {{}}
type X int
func (X) TestMethod(t *tt.T) {{}}
"#
        );
        let FileResult::Discovered(result) = discover("table_test.go", &source)? else {
            return Err("expected selected declarations".into());
        };
        assert_eq!(result.package, package);
        assert_eq!(result.role, role);
        assert_eq!(result.file, "table_test.go");
        assert!(result.damaged.is_empty() && result.unresolved_bindings.is_empty());
        assert_eq!(
            result
                .rows
                .iter()
                .map(|r| (r.name.as_str(), &r.kind))
                .collect::<Vec<_>>(),
            [
                ("Test", &Kind::Test),
                ("Test9", &Kind::Test),
                ("TestΩ", &Kind::Test),
                ("Testª", &Kind::Test),
                ("BenchmarkCase", &Kind::Benchmark),
                ("FuzzCase", &Kind::Fuzz),
                ("TestMain", &Kind::TestMain)
            ]
        );
        for row in &result.rows {
            assert_eq!(&source[row.body.clone()], "{}");
            assert!(source[row.declaration.clone()].starts_with(&format!("func {}(", row.name)));
        }
    }
    Ok(())
}

#[test]
fn testing_binding_role_and_hook_signature_discriminate_similar_spellings() -> Result<(), String> {
    let source = "package p\nimport \"testing\"\nfunc TestMain(*testing.T) {}\n";
    let FileResult::Discovered(good) = discover("demo_test.go", source)? else {
        return Err("expected test role".into());
    };
    assert_eq!(good.rows.len(), 1);
    assert_eq!(good.rows[0].kind, Kind::Test);
    for import in [
        "import testing \"example.org/imitation\"",
        "type testing struct{}",
        "import testing \"testing\"\nvar testing int",
    ] {
        let fake = source.replace("import \"testing\"", import);
        let FileResult::Discovered(result) = discover("demo_test.go", &fake)? else {
            return Err("expected test source".into());
        };
        assert!(result.rows.is_empty(), "{import}");
    }
    for file in [
        "demo.go",
        "vendor/demo_test.go",
        "testdata/demo_test.go",
        "_demo_test.go",
    ] {
        assert!(
            matches!(
                discover(file, source)?,
                FileResult::Excluded(_) | FileResult::MissingPackage
            ),
            "{file}"
        );
    }
    let generated = format!("// Code generated by tool. DO NOT EDIT.\n{source}");
    assert!(matches!(
        discover("demo_test.go", &generated)?,
        FileResult::Excluded(GoFileRole::Generated)
    ));
    Ok(())
}

#[test]
fn damaged_body_retains_valid_sibling_and_damaged_span() -> Result<(), String> {
    let source = "package p\nimport \"testing\"\nfunc TestBad(*testing.T) { return 1 + }\nfunc TestGood(*testing.T) {}\n";
    let FileResult::Discovered(result) = discover("demo_test.go", source)? else {
        return Err("expected partial discovery".into());
    };
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0].name, "TestGood");
    assert_eq!(result.damaged.len(), 1);
    assert!(source[result.damaged[0].clone()].starts_with("func TestBad"));
    Ok(())
}

#[test]
fn stale_source_or_graph_cannot_donate_a_testing_import() -> Result<(), String> {
    let file = "demo_test.go";
    let source = "package p\nimport tt \"testing\"\nfunc TestX(*tt.T) {}\n";
    let packages = packages(file, source)?;
    let Ownership::Module(package) = &packages.sources[file].ownership else {
        return Err("expected module".into());
    };
    for (revision, observed) in [
        (
            packages.currentness.as_str(),
            source.replace("testing", "example.org/other"),
        ),
        ("previous", source.to_owned()),
    ] {
        let project = ProjectFile {
            file,
            package,
            captured_source: source,
            revision,
        };
        let imports =
            GoAdapter::imports(file, Some(project), source, |_| Target::External, || false)
                .map_err(|e| format!("{e:?}"))?;
        let tree = parser::bounded_tree(&observed, || false).map_err(|e| format!("{e:?}"))?;
        let syntax = declarations::FileSyntax {
            path: file,
            source: &observed,
            root: tree.root_node(),
            role: GoFileRole::SamePackageTest,
        };
        let result = declarations::discover(syntax, &packages, &imports, || false)
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(result, FileResult::StaleInputs);
    }
    Ok(())
}

#[test]
fn examples_keep_the_last_output_group_and_explicit_empty_output() -> Result<(), String> {
    use declarations::ExampleOutput;
    let source = r#"package p
func Example_empty() {
    // Output:
}
func Example_noOutput() {
    println("// Output: text")
}
func Example_lines() {
    // Unordered output:
    // B
    // A
}
func Example_otherLast() {
    // Output: ignored

    // the actual last comment group
}
func Examplewrong(){}
func ExampleWrongParameter(n int){}
func ExampleWrongResult() int {return 1}
"#;
    let FileResult::Discovered(actual) = discover("demo_test.go", source)? else {
        return Err("expected examples".into());
    };
    let names: Vec<_> = actual.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Example_empty",
            "Example_noOutput",
            "Example_lines",
            "Example_otherLast"
        ]
    );
    let Kind::Example(ExampleOutput::Directive {
        span,
        expected,
        unordered,
    }) = &actual.rows[0].kind
    else {
        return Err("missing empty directive".into());
    };
    assert_eq!(&source[span.clone()], "// Output:");
    assert!(expected.is_empty() && !unordered);
    assert_eq!(actual.rows[1].kind, Kind::Example(ExampleOutput::Absent));
    let Kind::Example(ExampleOutput::Directive {
        expected,
        unordered,
        ..
    }) = &actual.rows[2].kind
    else {
        return Err("missing multiline output".into());
    };
    assert_eq!(expected, "B\nA\n");
    assert!(unordered);
    assert_eq!(actual.rows[3].kind, Kind::Example(ExampleOutput::Absent));
    assert_eq!(actual.schema_version, 2);
    assert!(!actual.project_revision.is_empty() && !actual.source_digest.is_empty());
    assert_eq!(
        FileResult::Discovered(actual),
        discover("demo_test.go", source)?
    );
    Ok(())
}

#[test]
fn last_comment_group_follows_go_example_output_rules() -> Result<(), String> {
    use declarations::ExampleOutput;
    let source = r#"package p
func Example_block() { /* Unordered output: B
A */ }
func Example_inline() {
  println("x") // explanation
  // Output: x
}
func Example_merged() {
  // explanation
  // Output: ignored
}
func Example_directive() {
  //go:noinline
  // Output: x
}
func Example_vertical() {
    //VTOutput: x
}
func Example_earlier() {
  // Output: x
  println("x")
}
"#;
    let source = source.replace("//VT", "//\u{000b}");
    let FileResult::Discovered(facts) = discover("demo_test.go", &source)? else {
        return Err("missing examples".into());
    };
    assert_eq!(facts.rows.len(), 6);
    for (row, expected) in facts.rows.iter().zip([
        Some((true, "B\nA\n")),
        Some((false, "x\n")),
        None,
        Some((false, "x\n")),
        Some((false, "x\n")),
        Some((false, "x\n")),
    ]) {
        let Kind::Example(output) = &row.kind else {
            return Err("wrong declaration kind".into());
        };
        let got = match output {
            ExampleOutput::Directive {
                unordered,
                expected,
                ..
            } => Some((*unordered, expected.as_str())),
            ExampleOutput::Absent => None,
            ExampleOutput::Unresolved(_) => return Err("unexpected limited comment group".into()),
        };
        assert_eq!(got, expected, "{}", row.name);
    }
    Ok(())
}

#[path = "subtest_tests.rs"]
mod subtest_tests;
