#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]

//! Each case is a small Go module, a diff to it, and what the adapter says.
//! The embedded Go program runs for real; nothing here is a recorded packet.

use super::GoAdapter;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::LanguageAdapter;
use crate::analysis::{AnalysisMode, AnalysisOptions};
use crate::config::OraclePolicy;
use crate::domain::{ExposureClass, Finding, RelatedTestMiss, StaticLimitKind};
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
        GoAdapter
            .analyze_diff(&options, &OraclePolicy::default(), changed)
            .map(|result| result.findings)
    }
}

/// Without a Go toolchain these cases cannot run, and must say so.
fn go_is_missing() -> bool {
    let missing = std::process::Command::new("go")
        .arg("version")
        .output()
        .map_or(true, |output| !output.status.success());
    if missing {
        eprintln!("SKIPPED: this test needs the Go toolchain on PATH");
    }
    missing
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    if go_is_missing() {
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
    assert!(
        rest.evidence
            .iter()
            .any(|line| line.starts_with("1 more possible gaps") && line.contains("m.go:5")),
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
    if go_is_missing() {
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
