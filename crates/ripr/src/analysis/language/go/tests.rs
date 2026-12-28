#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]

//! Each case is a small Go module, a diff to it, and what the adapter says.
//! The embedded Go program runs for real; nothing here is a recorded packet.

use super::GoAdapter;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::{LanguageAdapter, LanguageDiffResult};
use crate::analysis::{AnalysisMode, AnalysisOptions};
use crate::analysis_outcome::AnalysisLimitationKind;
use crate::config::OraclePolicy;
use crate::domain::{
    ExposureClass, Finding, OracleKind, RelatedTestMiss, RelationReason, StaticLimitKind,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Module(PathBuf);

impl Drop for Module {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Module {
    fn new() -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-go-adapter-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    }

    fn check(&self, changed: &[ChangedFile]) -> Result<Vec<Finding>, String> {
        self.run(changed).map(|result| result.findings)
    }

    fn run(&self, changed: &[ChangedFile]) -> Result<LanguageDiffResult, String> {
        let options = AnalysisOptions {
            root: self.0.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        };
        GoAdapter.analyze_diff(&options, &OraclePolicy::default(), changed)
    }
}

/// Without a Go toolchain these cases cannot run, and must say so. A run that
/// promised one with `RIPR_REQUIRE_GO=1` fails instead.
fn go_is_missing() -> Result<bool, String> {
    let missing = std::process::Command::new("go")
        .arg("version")
        .output()
        .map_or(true, |output| !output.status.success());
    if missing && std::env::var_os("RIPR_REQUIRE_GO").is_some_and(|value| value == "1") {
        return Err("RIPR_REQUIRE_GO=1, but no working `go` is on PATH".to_string());
    }
    if missing {
        eprintln!("SKIPPED: this test needs the Go toolchain on PATH");
    }
    Ok(missing)
}

/// A line-by-line diff that is exact for changes that keep surrounding lines.
fn diff(path: &str, old: &str, new: &str) -> ChangedFile {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let lines = |text: &[&str], end: usize| -> Vec<ChangedLine> {
        (head..end)
            .map(|index| ChangedLine {
                line: index + 1,
                text: text[index].to_string(),
                new_side_line: index + 1,
            })
            .collect()
    };
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: lines(&new, new.len() - tail),
        removed_lines: lines(&old, old.len() - tail),
    }
}

/// Runs one single-file change against one test file.
fn check(old: &str, new: &str, test: &str) -> Result<Vec<Finding>, String> {
    let module = Module::new()?;
    module.write("go.mod", "module example.com/m\n\ngo 1.21\n")?;
    module.write("m.go", new)?;
    module.write("m_test.go", test)?;
    module.check(&[diff("m.go", old, new)])
}

const LIMIT_OLD: &str = "package m\n\nfunc Free(total int) bool {\n\treturn total > 100\n}\n";
const LIMIT_NEW: &str = "package m\n\nfunc Free(total int) bool {\n\treturn total >= 100\n}\n";

fn limit_test(rows: &str) -> String {
    format!(
        "package m\n\nimport \"testing\"\n\nfunc TestFree(t *testing.T) {{\n\tfor _, tt := range []struct {{\n\t\tname string\n\t\ttotal int\n\t\twant bool\n\t}}{{\n{rows}\t}} {{\n\t\tt.Run(tt.name, func(t *testing.T) {{\n\t\t\tif got := Free(tt.total); got != tt.want {{\n\t\t\t\tt.Errorf(\"Free(%d) = %v\", tt.total, got)\n\t\t\t}}\n\t\t}})\n\t}}\n}}\n"
    )
}

fn only(findings: Vec<Finding>) -> Result<Finding, String> {
    let count = findings.len();
    match findings.into_iter().next() {
        Some(finding) if count == 1 => Ok(finding),
        _ => Err(format!("expected one finding, got {count}")),
    }
}

#[test]
fn a_boundary_no_row_uses_names_the_test_and_the_input() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let rows = "\t\t{\"small\", 99, false},\n\t\t{\"large\", 101, true},\n";
    let finding = only(check(LIMIT_OLD, LIMIT_NEW, &limit_test(rows))?)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.probe.location.line, 4);
    let missing = &finding.activation.missing_discriminators;
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].value, "total == 100");
    let test = finding.related_tests.first().ok_or("no related test")?;
    assert!(test.name.starts_with("TestFree"), "{}", test.name);
    assert_eq!(test.miss, Some(RelatedTestMiss::MissingInput));
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "suggested_verify_command: go test -count=1 -run '^TestFree$' ."),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn adding_the_boundary_row_closes_the_same_gap() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let before = "\t\t{\"small\", 99, false},\n\t\t{\"large\", 101, true},\n";
    let after = "\t\t{\"small\", 99, false},\n\t\t{\"exact\", 100, true},\n";
    let open = only(check(LIMIT_OLD, LIMIT_NEW, &limit_test(before))?)?;
    let closed = only(check(LIMIT_OLD, LIMIT_NEW, &limit_test(after))?)?;
    assert_eq!(closed.class, ExposureClass::Exposed);
    assert!(open.canonical_gap.is_some());
    assert_eq!(open.canonical_gap, closed.canonical_gap);
    assert!(closed.activation.missing_discriminators.is_empty());
    assert!(
        !closed
            .evidence
            .iter()
            .any(|line| line.contains("suggested_"))
    );
    Ok(())
}

/// The new limit is noticed far above it, and never tried at it.
#[test]
fn a_new_limit_is_reported_until_a_test_uses_the_limit_itself() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\nfunc Name(s string) bool {\n\treturn s != \"\"\n}\n";
    let new = "package m\n\nfunc Name(s string) bool {\n\tif len(s) > 4 {\n\t\treturn false\n\t}\n\treturn s != \"\"\n}\n";
    let test = |extra: &str| {
        format!(
            "package m\n\nimport \"testing\"\n\nfunc TestName(t *testing.T) {{\n\tif !Name(\"abc\") || Name(\"abcdefg\"){extra} {{\n\t\tt.Fatal(\"wrong\")\n\t}}\n}}\n"
        )
    };
    let open = only(check(old, new, &test(""))?)?;
    assert_eq!(open.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        open.activation
            .missing_discriminators
            .first()
            .map(|missing| missing.value.as_str()),
        Some("len(s) == 4")
    );
    let closed = only(check(old, new, &test(" || !Name(\"abcd\")"))?)?;
    assert_eq!(closed.class, ExposureClass::Exposed);
    assert_eq!(open.canonical_gap, closed.canonical_gap);
    Ok(())
}

const PARSE_OLD: &str = "package m\n\nimport \"errors\"\n\nvar (\n\tErrEmpty = errors.New(\"empty\")\n\tErrShort = errors.New(\"short\")\n)\n\nfunc Parse(s string) (int, error) {\n\tif s == \"\" {\n\t\treturn 0, ErrShort\n\t}\n\treturn len(s), nil\n}\n";

fn parse_test(check: &str) -> String {
    format!(
        "package m\n\nimport (\n\t\"errors\"\n\t\"testing\"\n)\n\nvar _ = errors.Is\n\nfunc TestParse(t *testing.T) {{\n\t_, err := Parse(\"\")\n\tif {check} {{\n\t\tt.Fatal(err)\n\t}}\n}}\n"
    )
}

#[test]
fn only_a_check_of_the_exact_error_notices_a_different_error() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let new = PARSE_OLD.replace("return 0, ErrShort", "return 0, ErrEmpty");
    let loose = only(check(PARSE_OLD, &new, &parse_test("err == nil"))?)?;
    assert_eq!(loose.class, ExposureClass::ReachableUnrevealed);
    let step = loose.recommended_next_step.unwrap_or_default();
    assert!(
        step.contains("TestParse") && step.contains("errors.Is"),
        "{step}"
    );
    let exact = only(check(
        PARSE_OLD,
        &new,
        &parse_test("!errors.Is(err, ErrEmpty)"),
    )?)?;
    assert_eq!(exact.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_method_the_standard_library_calls_is_never_reported_as_unreached() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let source = |result: &str| {
        format!(
            "package m\n\nimport \"errors\"\n\nvar ErrInner = errors.New(\"inner\")\n\ntype wrapped struct{{ cause error }}\n\nfunc (w *wrapped) Error() string {{ return \"wrapped\" }}\nfunc (w *wrapped) Unwrap() error {{ return {result} }}\n\nfunc Run() error {{ return &wrapped{{cause: ErrInner}} }}\n"
        )
    };
    let test = "package m\n\nimport (\n\t\"errors\"\n\t\"testing\"\n)\n\nfunc TestRun(t *testing.T) {\n\tif err := Run(); !errors.Is(err, ErrInner) {\n\t\tt.Fatal(err)\n\t}\n}\n";
    let finding = only(check(&source("nil"), &source("w.cause"), test)?)?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert_ne!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn swapping_the_branches_of_an_if_is_not_a_gap() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let source = |body: &str| format!("package m\n\nfunc Sign(n int) string {{\n{body}}}\n");
    let old = source("\tif n > 0 {\n\t\treturn \"up\"\n\t} else {\n\t\treturn \"down\"\n\t}\n");
    let new = source("\tif n <= 0 {\n\t\treturn \"down\"\n\t} else {\n\t\treturn \"up\"\n\t}\n");
    let test = "package m\n\nimport \"testing\"\n\nfunc TestSign(t *testing.T) {\n\tif Sign(3) == \"\" {\n\t\tt.Fatal(\"empty\")\n\t}\n}\n";
    let finding = only(check(&old, &new, test)?)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn a_replaced_error_return_is_compared_with_the_old_one() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let source = |result: &str| {
        format!(
            "package m\n\nimport \"errors\"\n\nfunc fail(reason string) (int, error) {{ return 0, errors.New(reason) }}\n\nfunc Get(n int) (int, error) {{\n\tif n < 0 {{\n\t\t{result}\n\t}}\n\treturn n, nil\n}}\n"
        )
    };
    let test = |check: &str| {
        format!(
            "package m\n\nimport \"testing\"\n\nfunc TestGet(t *testing.T) {{\n\t_, err := Get(-1)\n\tif {check} {{\n\t\tt.Fatal(err)\n\t}}\n}}\n"
        )
    };
    let (old, new) = (
        source("return 0, errors.New(\"bad\")"),
        source("return fail(\"negative\")"),
    );
    let loose = only(check(&old, &new, &test("err == nil"))?)?;
    assert_eq!(loose.class, ExposureClass::ReachableUnrevealed);
    let exact = only(check(
        &old,
        &new,
        &test("err == nil || err.Error() != \"negative\""),
    )?)?;
    assert_eq!(exact.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_status_check_does_not_vouch_for_the_response_body() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\nimport (\n\t\"io\"\n\t\"net/http\"\n)\n\nfunc Health(w http.ResponseWriter, r *http.Request) {\n\tw.WriteHeader(http.StatusAccepted)\n\tio.WriteString(w, \"up\")\n}\n";
    let new = old.replace("\"up\"", "\"ready\"");
    let test = |check: &str| {
        format!(
            "package m\n\nimport (\n\t\"net/http\"\n\t\"net/http/httptest\"\n\t\"testing\"\n)\n\nfunc TestHealth(t *testing.T) {{\n\trec := httptest.NewRecorder()\n\tHealth(rec, httptest.NewRequest(http.MethodGet, \"/\", nil))\n\tif {check} {{\n\t\tt.Fatal(\"bad response\")\n\t}}\n}}\n"
        )
    };
    let status = only(check(old, &new, &test("rec.Code != 202"))?)?;
    assert_eq!(status.class, ExposureClass::ReachableUnrevealed);
    let body = only(check(old, &new, &test("rec.Body.String() != \"ready\""))?)?;
    assert_eq!(body.class, ExposureClass::Exposed);
    Ok(())
}

/// A call that cannot be resolved must never turn into "no test reaches this".
#[test]
fn an_unresolved_interface_call_is_undecided_and_never_a_gap() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\nimport \"plugin\"\n\ntype Rule interface{ Allow(n int) bool }\n\ntype Max struct{}\n\nfunc (Max) Allow(n int) bool { return n < 5 }\n\nfunc Load(p *plugin.Plugin) Rule {\n\ts, _ := p.Lookup(\"R\")\n\tr, _ := s.(Rule)\n\treturn r\n}\n";
    let new = old.replace("n < 5", "n <= 5");
    let test = "package m\n\nimport (\n\t\"plugin\"\n\t\"testing\"\n)\n\nfunc TestRule(t *testing.T) {\n\tp, _ := plugin.Open(\"x.so\")\n\tif !Load(p).Allow(3) {\n\t\tt.Fatal(\"refused\")\n\t}\n}\n";
    let finding = only(check(old, &new, test)?)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    Ok(())
}

#[test]
fn a_short_report_counts_what_it_leaves_out() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\nfunc a() int { return 1 }\nfunc b() int { return 1 }\nfunc c() int { return 1 }\n";
    let new = old.replace("return 1", "return 2");
    let test = "package m\n\nimport \"testing\"\n\nfunc TestNone(t *testing.T) {}\n";
    let findings = check(old, &new, test)?;
    let gaps = findings
        .iter()
        .filter(|finding| finding.class == ExposureClass::NoStaticPath)
        .count();
    assert_eq!(gaps, 2);
    let rest = findings.last().ok_or("no findings")?;
    assert_eq!(rest.class, ExposureClass::StaticUnknown);
    assert_eq!(
        rest.missing,
        ["1 more possible gap, not listed as a finding"]
    );
    assert!(
        rest.evidence
            .iter()
            .any(|line| line.starts_with("1 more possible gap, not listed")
                && line.contains("m.go:5")),
        "{:?}",
        rest.evidence
    );
    Ok(())
}

#[test]
fn a_change_without_go_code_needs_no_toolchain() -> Result<(), String> {
    let module = Module::new()?;
    let go_mod = ChangedFile {
        path: PathBuf::from("go.mod"),
        added_lines: Vec::new(),
        removed_lines: Vec::new(),
    };
    assert!(module.check(&[go_mod])?.is_empty());
    Ok(())
}

/// The whole adapter, not only its file rule: a sparse checkout is partial.
#[test]
fn a_changed_file_missing_from_the_worktree_is_a_limitation() -> Result<(), String> {
    let module = Module::new()?;
    let result = module.run(&[diff("gone.go", LIMIT_OLD, LIMIT_NEW)])?;
    assert!(result.findings.is_empty());
    assert_eq!(result.changed_files, 0);
    let [limitation] = result.limitations.as_slice() else {
        return Err(format!("{:?}", result.limitations));
    };
    assert_eq!(
        limitation.kind,
        AnalysisLimitationKind::ChangedFileAbsentFromWorktree
    );
    assert_eq!(limitation.path.as_deref(), Some("gone.go"));
    Ok(())
}

#[test]
fn a_file_outside_any_module_is_listed_as_undecided() -> Result<(), String> {
    let module = Module::new()?;
    module.write("m.go", LIMIT_NEW)?;
    let finding = only(module.check(&[diff("m.go", LIMIT_OLD, LIMIT_NEW)])?)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.evidence.iter().any(|line| line.contains("go.mod")));
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::GoModuleGraphUnresolved)
    );
    Ok(())
}

#[test]
fn a_nested_module_is_analyzed_from_its_own_root() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let module = Module::new()?;
    module.write("svc/go.mod", "module example.com/svc\n\ngo 1.21\n")?;
    module.write("svc/m.go", LIMIT_NEW)?;
    module.write("svc/m_test.go", &limit_test("\t\t{\"small\", 1, false},\n"))?;
    let finding = only(module.check(&[diff("svc/m.go", LIMIT_OLD, LIMIT_NEW)])?)?;
    assert_eq!(finding.probe.location.file, Path::new("svc/m.go"));
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "suggested_verify_cwd: svc")
    );
    Ok(())
}

/// The helper and this crate agree on the names of the packet's fields.
#[test]
fn the_helper_names_direct_calls_checks_and_lines_it_did_not_evaluate() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\ntype T struct {\n\tA int `json:\"a\"`\n}\n\nfunc in(n int) bool { return n > 5 }\n\nfunc Out(n int) bool { return in(n) }\n";
    let new = old.replace("n > 5", "n >= 5").replace("\"a\"", "\"b\"");
    let result = |call: &str| -> Result<LanguageDiffResult, String> {
        let module = Module::new()?;
        module.write("go.mod", "module example.com/m\n\ngo 1.21\n")?;
        module.write("m.go", &new)?;
        module.write("m_test.go", &format!("package m\n\nimport \"testing\"\n\nfunc TestOut(t *testing.T) {{\n\tif {call}(5) != true {{\n\t\tt.Fatal(\"5\")\n\t}}\n}}\n"))?;
        module.run(&[diff("m.go", old, &new)])
    };
    for (call, relation) in [
        ("in", RelationReason::DirectOwnerCall),
        ("Out", RelationReason::HelperOwnerCall),
    ] {
        let result = result(call)?;
        let related: Vec<_> = result
            .findings
            .iter()
            .filter(|finding| finding.class == ExposureClass::Exposed)
            .flat_map(|finding| &finding.related_tests)
            .map(|test| (test.relation_reason, test.oracle_kind.clone()))
            .collect();
        assert_eq!(related, [(Some(relation), OracleKind::ExactValue)]);
        assert!(
            result.limitations.iter().any(|limitation| limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("m.go:4"))),
            "{:?}",
            result.limitations
        );
    }
    Ok(())
}

/// Runs one change to `m.go` in a module that also holds `more`.
fn run_with(old: &str, new: &str, more: &[(&str, &str)]) -> Result<LanguageDiffResult, String> {
    let module = Module::new()?;
    module.write("go.mod", "module example.com/m\n\ngo 1.21\n")?;
    module.write("m.go", new)?;
    for (path, text) in more {
        module.write(path, text)?;
    }
    module.run(&[diff("m.go", old, new)])
}

/// The new-file lines of `m.go` that the run says it did not compare.
fn open_lines(result: &LanguageDiffResult) -> Vec<usize> {
    let mut lines: Vec<usize> = result
        .limitations
        .iter()
        .filter_map(|limitation| limitation.bounded_detail.as_deref())
        .flat_map(|detail| detail.split("m.go:").skip(1))
        .filter_map(|rest| {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .collect();
    lines.sort_unstable();
    lines
}

/// Order, imports and field order change what a program does without changing
/// any one expression.
#[test]
fn a_change_of_order_or_import_is_named_unless_it_cannot_matter() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let cases = |first: &str, second: &str| {
        format!(
            "package m\n\nfunc Kind(n int) int {{\n\tswitch {{\n\tcase {first}:\n\t\treturn n\n\tcase {second}:\n\t\treturn n\n\t}}\n\treturn 0\n}}\n"
        )
    };
    let values = |first: u8, second: u8| {
        cases("", "")
            .replace("switch {", "switch n {")
            .replacen("case :", &format!("case {first}:"), 1)
            .replacen("case :", &format!("case {second}:"), 1)
    };
    let import = |path: &str| {
        format!(
            "package m\n\nimport \"{path}\"\n\nfunc E(s string) string {{ return template.HTMLEscapeString(s) }}\n"
        )
    };
    let fields = |lines: &str| format!("package m\n\ntype T struct {{\n{lines}}}\n");
    for (what, old, new, open) in [
        (
            "cases",
            cases("n > 1", "n > 2"),
            cases("n > 2", "n > 1"),
            true,
        ),
        ("constant cases", values(1, 2), values(2, 1), false),
        (
            "import",
            import("text/template"),
            import("html/template"),
            true,
        ),
        (
            "fields",
            fields("\tA int\n\tB int\n"),
            fields("\tB int\n\tA int\n"),
            true,
        ),
        (
            "new type",
            fields(""),
            fields("") + "\ntype U struct{ A int }\n\nconst C = 1\n",
            false,
        ),
        (
            "any",
            "package m\n\nfunc F(x interface{}) bool { return x == nil }\n".to_string(),
            "package m\n\nfunc F(x any) bool { return x == nil }\n".to_string(),
            false,
        ),
        (
            "parameter name",
            "package m\n\nfunc F(a int) int { return a + 1 }\n".to_string(),
            "package m\n\nfunc F(b int) int { return b + 1 }\n".to_string(),
            false,
        ),
    ] {
        let result = run_with(&old, &new, &[])?;
        assert_eq!(
            !open_lines(&result).is_empty(),
            open,
            "{what}: {:?}",
            result.limitations
        );
        assert_eq!(!result.findings.is_empty(), open, "{what}");
    }
    Ok(())
}

/// One checked entry of a table does not speak for its neighbours.
#[test]
fn a_checked_entry_of_a_literal_leaves_the_others_open() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let table = |values: [u8; 3]| {
        format!(
            "package m\n\nvar names = map[string]int{{\n\t\"a\": {},\n\t\"b\": {},\n\t\"c\": {},\n}}\n\nfunc Get(s string) int {{ return names[s] }}\n",
            values[0], values[1], values[2]
        )
    };
    let test = "package m\n\nimport \"testing\"\n\nfunc TestGet(t *testing.T) {\n\tif Get(\"b\") != 20 {\n\t\tt.Fatal(\"b\")\n\t}\n}\n";
    let result = run_with(
        &table([1, 2, 3]),
        &table([10, 20, 30]),
        &[("m_test.go", test)],
    )?;
    let exposed: Vec<usize> = result
        .findings
        .iter()
        .filter(|finding| finding.class == ExposureClass::Exposed)
        .map(|finding| finding.probe.location.line)
        .collect();
    assert_eq!(exposed, [5]);
    assert_eq!(open_lines(&result), [4, 6]);
    Ok(())
}

/// `go test` cannot run a package that does not type-check.
#[test]
fn tests_that_do_not_build_notice_nothing() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let test = limit_test("\t\t{\"exact\", 100, true},\n");
    let works = run_with(LIMIT_OLD, LIMIT_NEW, &[("m_test.go", &test)])?;
    assert_eq!(only(works.findings)?.class, ExposureClass::Exposed);

    let broken = "package m\n\nvar n int = \"text\"\n";
    let result = run_with(
        LIMIT_OLD,
        LIMIT_NEW,
        &[("m_test.go", &test), ("n_test.go", broken)],
    )?;
    assert!(
        result.limitations.iter().any(|limitation| limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("n_test.go:3"))),
        "{:?}",
        result.limitations
    );
    let finding = only(result.findings)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("type-check"))
    );
    Ok(())
}

/// The packet keeps a bounded list of tests, and always the one that notices.
#[test]
fn the_test_that_notices_is_named_among_many() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let mut test = "package m\n\nimport \"testing\"\n".to_string();
    for n in 0..60 {
        test += &format!("\nfunc TestA{n:02}(t *testing.T) {{ Free({n}) }}\n");
    }
    test += "\nfunc TestZ(t *testing.T) {\n\tif !Free(100) {\n\t\tt.Fatal(\"100\")\n\t}\n}\n";
    let finding = only(check(LIMIT_OLD, LIMIT_NEW, &test)?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    assert_eq!(names, ["TestZ"]);
    Ok(())
}

#[test]
fn a_module_that_fails_does_not_take_the_others_along() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let module = Module::new()?;
    module.write("good/go.mod", "module example.com/good\n\ngo 1.21\n")?;
    module.write("bad/go.mod", "this is not a go.mod file\n")?;
    for dir in ["good", "bad"] {
        module.write(&format!("{dir}/m.go"), LIMIT_NEW)?;
        module.write(
            &format!("{dir}/m_test.go"),
            &limit_test("\t\t{\"exact\", 100, true},\n"),
        )?;
    }
    let (good, bad) = (
        diff("good/m.go", LIMIT_OLD, LIMIT_NEW),
        diff("bad/m.go", LIMIT_OLD, LIMIT_NEW),
    );
    let result = module.run(&[bad.clone(), good])?;
    assert!(
        result.findings.iter().any(|finding| {
            finding.class == ExposureClass::Exposed
                && finding.probe.location.file == Path::new("good/m.go")
        }),
        "{:?}",
        result.findings
    );
    assert_eq!(result.skipped_files, 1);
    let [failure] = result.limitations.as_slice() else {
        return Err(format!("{:?}", result.limitations));
    };
    assert_eq!(failure.kind, AnalysisLimitationKind::ProducerFailure);
    let detail = failure.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("`bad`") && detail.contains("bad/m.go"),
        "{detail}"
    );

    // With no module left, the failure is the result.
    let error = module
        .run(&[bad])
        .err()
        .ok_or("a failed run reads as clean")?;
    assert!(error.contains("the module in bad"), "{error}");
    Ok(())
}

/// A test counts only when it surely runs, is built, and its failure is passed on.
#[test]
fn a_test_that_may_not_report_its_failure_notices_nothing() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let test = |imports: &str, body: &str| {
        format!(
            "package m\n\nimport (\n\t\"testing\"\n{imports})\n\n{body}\nfunc TestFree(t *testing.T) {{\n\tif !Free(100) {{\n\t\tt.Fatal(\"100\")\n\t}}\n}}\n"
        )
    };
    let main = |code: &str| {
        test(
            "\t\"os\"\n",
            &format!(
                "func TestMain(m *testing.M) {{ os.Exit(run(m)) }}\n\nfunc run(m *testing.M) int {{\n\tif os.Getenv(\"DB\") == \"\" {{\n\t\treturn {code}\n\t}}\n\treturn m.Run()\n}}\n"
            ),
        )
    };
    let other = ("z/z.go", "package z\n\nimport _ \"example.com/m\"\n");
    let internal = ("a/internal/b/b.go", "package b\n");
    for (what, text, class) in [
        ("exits early with 1", main("1"), ExposureClass::Exposed),
        (
            "exits early with 0",
            main("0"),
            ExposureClass::StaticUnknown,
        ),
        (
            "ignores the exit code",
            test(
                "\t\"os\"\n",
                "func TestMain(m *testing.M) {\n\tm.Run()\n\tos.Exit(0)\n}\n",
            ),
            ExposureClass::StaticUnknown,
        ),
        (
            "embeds nothing",
            test("\t_ \"embed\"\n", "//go:embed no.txt\nvar golden string\n"),
            ExposureClass::StaticUnknown,
        ),
        (
            "imports an internal package of another",
            test("\t_ \"example.com/m/a/internal/b\"\n", ""),
            ExposureClass::StaticUnknown,
        ),
        (
            "imports a package that needs this one",
            test("\t_ \"example.com/m/z\"\n", ""),
            ExposureClass::StaticUnknown,
        ),
    ] {
        let result = run_with(
            LIMIT_OLD,
            LIMIT_NEW,
            &[("m_test.go", &text), other, internal],
        )?;
        assert_eq!(only(result.findings)?.class, class, "{what}");
    }
    Ok(())
}

/// Each of two changes put back alone can say the opposite of both together.
#[test]
fn changes_that_act_together_are_undecided() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let code = |a: &str, b: &str, kind: &str| {
        format!(
            "package m\n\nfunc F() ({kind}, {kind}) {{\n\ta := {a}\n\tb := {b}\n\treturn a, b\n}}\n"
        )
    };
    let test = |fails: &str| {
        format!(
            "package m\n\nimport \"testing\"\n\nfunc TestF(t *testing.T) {{\n\tif a, b := F(); {fails} {{\n\t\tt.Fatal(a, b)\n\t}}\n}}\n"
        )
    };
    let (numbers, flags) = (("50", "50"), ("false", "false"));
    for (old, new, kind, fails, undecided) in [
        (numbers, ("60", "40"), "int", "a+b != 100", true),
        (numbers, ("60", "40"), "int", "a != 60 || b != 40", false),
        (flags, ("true", "true"), "bool", "!a && !b", true),
    ] {
        let findings = check(
            &code(old.0, old.1, kind),
            &code(new.0, new.1, kind),
            &test(fails),
        )?;
        let class = if undecided {
            ExposureClass::StaticUnknown
        } else {
            ExposureClass::Exposed
        };
        assert!(
            findings.iter().all(|finding| finding.class == class),
            "{fails}: {findings:?}"
        );
    }
    Ok(())
}

/// A constant can change its value although its own line does not change.
#[test]
fn a_constant_that_another_line_moves_is_named() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let list = |names: &str| {
        format!("package m\n\nconst (\n\tA = iota\n{names})\n\nfunc F() int {{ return B }}\n")
    };
    for (old, new, lines) in [
        ("\tB\n", "\tNew\n\tB\n", vec![6]),
        ("\tOld\n\tB\n", "\tB\n", vec![5]),
        ("\tB\n", "\tB\n\tNew\n", vec![]),
    ] {
        assert_eq!(
            open_lines(&run_with(&list(old), &list(new), &[])?),
            lines,
            "{new}"
        );
    }
    Ok(())
}

/// Of two equal lines the diff may name the first as new. The one that it says
/// stood there before then gets no answer of its own.
#[test]
fn a_line_that_stood_there_before_gets_no_answer() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let module = Module::new()?;
    module.write("go.mod", "module example.com/m\n\ngo 1.21\n")?;
    module.write(
        "m.go",
        "package m\n\nfunc F(n int) int {\n\tn++\n\tn++\n\treturn n\n}\n",
    )?;
    module.write(
        "m_test.go",
        "package m\n\nimport \"testing\"\n\nfunc TestF(t *testing.T) {\n\tif got := F(1); got != 3 {\n\t\tt.Fatal(got)\n\t}\n}\n",
    )?;
    for (line, class) in [
        (5, ExposureClass::Exposed),
        (4, ExposureClass::StaticUnknown),
    ] {
        let finding = only(module.check(&[ChangedFile {
            path: PathBuf::from("m.go"),
            added_lines: vec![ChangedLine {
                line,
                text: "\tn++".to_string(),
                new_side_line: line,
            }],
            removed_lines: Vec::new(),
        }])?)?;
        assert_eq!(finding.class, class, "line {line}: {finding:?}");
    }
    Ok(())
}

/// Tests outside the package may import a package that itself imports the one
/// under test. `go test` then builds both against one version of it.
#[test]
fn a_test_and_a_package_it_imports_see_one_version() -> Result<(), String> {
    if go_is_missing()? {
        return Ok(());
    }
    let old = "package m\n\ntype T struct{ N int }\n\nfunc Free(total int) bool {\n\treturn total > 100\n}\n";
    let new = old.replace("> 100", ">= 100");
    let result = run_with(
        old,
        &new,
        &[
            (
                "export_test.go",
                "package m\n\nfunc Of(n int) T { return T{n} }\n",
            ),
            (
                "b/b.go",
                "package b\n\nimport \"example.com/m\"\n\nfunc Free(t m.T) bool { return m.Free(t.N) }\n",
            ),
            (
                "m_test.go",
                "package m_test\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m\"\n\t\"example.com/m/b\"\n)\n\nfunc TestFree(t *testing.T) {\n\tif !b.Free(m.Of(100)) {\n\t\tt.Fatal(\"100\")\n\t}\n}\n",
            ),
        ],
    )?;
    let finding = only(result.findings)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}
