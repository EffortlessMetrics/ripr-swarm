//! Helper-borne method entry (#19010, RIPR-SPEC-0159): a same-file assertion
//! helper makes the receiver call, and the receiver is typed from the helper's
//! own body. End-to-end through `check_workspace` so the production relation,
//! chain and classification path decides, never a helper's output alone.

use crate::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo {
    root: PathBuf,
}

impl Repo {
    /// Writes `files` (the post-change tree) and a diff that turns line
    /// `line` of `changed` from `before` into the file's own text at `line`.
    fn create(
        files: &[(&str, &str)],
        changed: &str,
        line: usize,
        before: &str,
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-helper-borne-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        std::fs::create_dir_all(&repo.root).map_err(|error| error.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"hb\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        let mut after_text = None;
        for (relative, source) in files {
            let path = repo.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, source).map_err(|error| error.to_string())?;
            if *relative == changed {
                after_text = Some(*source);
            }
        }
        let after_text = after_text.ok_or("premise: the changed file is one of the files")?;
        let lines: Vec<&str> = after_text.lines().collect();
        let after = lines
            .get(line - 1)
            .ok_or("premise: the changed line exists")?;
        let mut diff = format!(
            "diff --git a/{changed} b/{changed}\nindex 1111111..2222222 100644\n--- a/{changed}\n+++ b/{changed}\n@@ -1,{n} +1,{n} @@\n",
            n = lines.len()
        );
        for (at, text) in lines.iter().enumerate() {
            if at + 1 == line {
                diff.push_str(&format!("-{before}\n+{after}\n"));
            } else {
                diff.push_str(&format!(" {text}\n"));
            }
        }
        std::fs::write(repo.root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        Ok(repo)
    }

    fn finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.family == ProbeFamily::Predicate);
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding, got {other:?}"
            )),
        }
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const A1_LIB: &str = "mod eval;\npub struct Req { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool { eval::matches_req(self, x) }\n}\n";
const A1_EVAL: &str = "use crate::Req;\npub(crate) fn matches_req(r: &Req, x: u32) -> bool { matches_impl(r, x) }\nfn matches_impl(r: &Req, x: u32) -> bool { matches_caret(r, x) }\nfn matches_caret(r: &Req, x: u32) -> bool {\n    if x >= r.v { return true; }\n    false\n}\n";

const CMP: &str = "pub struct Cmp { pub v: u32 }\nimpl Cmp {\n    pub fn matches(&self, x: u32) -> bool { x == self.v }\n}\n";

/// The `Req::matches` chain of the issue: the method forwards to
/// `eval::matches_req`, two private free functions below it hold the changed
/// predicate. `lib_extra` adds items to the library (a rival type).
fn deep(lib_extra: &str, tests: &[(&str, &str)]) -> Result<Finding, String> {
    let lib = format!("{A1_LIB}{lib_extra}");
    let mut files = vec![("src/lib.rs", lib.as_str()), ("src/eval.rs", A1_EVAL)];
    files.extend_from_slice(tests);
    Repo::create(&files, "src/eval.rs", 5, "    if x > r.v { return true; }")?.finding()
}

/// The changed predicate one hop below the method, in the same file.
fn flat(lib: &str, line: usize, tests: &[(&str, &str)]) -> Result<Finding, String> {
    let mut files = vec![("src/lib.rs", lib)];
    files.extend_from_slice(tests);
    Repo::create(
        &files,
        "src/lib.rs",
        line,
        "    if x > r.v { return true; }",
    )?
    .finding()
}

const FLAT: &str = "pub struct Req { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool { inner(self, x) }\n}\nfn inner(r: &Req, x: u32) -> bool {\n    if x >= r.v { return true; }\n    false\n}\n";
const FLAT_CMP: &str = "pub struct Req { pub v: u32 }\npub struct Cmp { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool { inner(self, x) }\n}\nimpl Cmp {\n    pub fn matches(&self, x: u32) -> bool { x == self.v }\n}\nfn inner(r: &Req, x: u32) -> bool {\n    if x >= r.v { return true; }\n    false\n}\n";
/// The changed predicate is the method body itself.
const METHOD_OWNER: &str = "pub struct Req { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool {\n        if x >= self.v { return true; }\n        false\n    }\n}\n";
const METHOD_OWNER_CMP: &str = "pub struct Req { pub v: u32 }\npub struct Cmp { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool {\n        if x >= self.v { return true; }\n        false\n    }\n}\nimpl Cmp {\n    pub fn matches(&self, x: u32) -> bool { x == self.v }\n}\n";

const HELPER_ASSERT: &str = "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v), \"no {}\", v); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n";
const HELPER_EQ: &str = "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert_eq!(req.matches(v), true, \"no {}\", v); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n";
const DIRECT: &str =
    "use hb::Req;\n#[test]\nfn test_basic() { let r = Req{v:1}; assert!(r.matches(2)); }\n";

fn t(source: &'static str) -> [(&'static str, &'static str); 1] {
    [("tests/t.rs", source)]
}

fn describe(finding: &Finding) -> String {
    format!(
        "{:?} related={:?}",
        finding.class,
        finding
            .related_tests
            .iter()
            .map(|test| (&test.name, &test.oracle))
            .collect::<Vec<_>>()
    )
}

/// The test is related as a reach-only neighbour: `infection_unknown`, never
/// `exposed`/`weakly_exposed`, with `test_basic` named.
fn assert_related(label: &str, finding: &Finding) {
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{label}: {}",
        describe(finding)
    );
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "test_basic"),
        "{label}: {}",
        describe(finding)
    );
}

fn assert_unrelated(label: &str, finding: &Finding) {
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "{label}: {}",
        describe(finding)
    );
    assert!(
        finding.related_tests.is_empty(),
        "{label}: {}",
        describe(finding)
    );
}

#[test]
fn helper_borne_plain_assert_relates_a_deep_owner_through_the_method_entry() -> Result<(), String> {
    // The issue's full shape: test -> helper `assert!(req.matches(v))` ->
    // `Req::matches` -> `eval::matches_req` -> `matches_impl` -> owner.
    assert_related("a1", &deep("", &t(HELPER_ASSERT))?);
    // The same call written in the test body is the reference class.
    let direct = deep("", &t(DIRECT))?;
    assert_related("direct", &direct);
    assert_eq!(
        deep("", &t(HELPER_ASSERT))?.class,
        direct.class,
        "the helper-borne call reads as the same call in the test body"
    );
    Ok(())
}

#[test]
fn helper_borne_receiver_forms_relate_by_the_helpers_own_binding() -> Result<(), String> {
    for (label, test) in [
        (
            "let in the helper",
            "use hb::Req;\nfn assert_match(v: u32) { let r = Req{v:1}; assert!(r.matches(v)); }\n#[test]\nfn test_basic() { assert_match(2); }\n",
        ),
        (
            "&mut parameter",
            "use hb::Req;\nfn assert_match(req: &mut Req, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let mut r = Req{v:1}; assert_match(&mut r, 2); }\n",
        ),
        (
            "by-value parameter",
            "use hb::Req;\nfn assert_match(req: Req, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { assert_match(Req{v:1}, 2); }\n",
        ),
    ] {
        assert_related(label, &deep("", &[("tests/t.rs", test)])?);
    }
    Ok(())
}

#[test]
fn assert_eq_helper_parameter_receiver_relates_an_owner_below_the_method() -> Result<(), String> {
    // Cause 2 alone: the `assert_eq!` helper already lends its call; only the
    // receiver typing (the helper's parameter) was missing. Same-file owner
    // one private hop below the method, no module-qualified hop.
    assert_related("flat", &flat(FLAT, 6, &t(HELPER_EQ))?);
    assert_related("deep", &deep("", &t(HELPER_EQ))?);
    Ok(())
}

#[test]
fn plain_assert_helper_relates_the_method_owner_itself() -> Result<(), String> {
    // Cause 1 alone: the owner is the method the helper calls.
    let finding = Repo::create(
        &[("src/lib.rs", METHOD_OWNER), ("tests/t.rs", HELPER_ASSERT)],
        "src/lib.rs",
        4,
        "        if x > self.v { return true; }",
    )?
    .finding()?;
    assert_related("method owner", &finding);
    Ok(())
}

#[test]
fn shared_method_name_with_a_resolved_receiver_still_relates() -> Result<(), String> {
    // Cause 3 alone: the call is written in the test body, so only the
    // second type's same-named method stood in the way.
    assert_related("deep direct", &deep(CMP, &t(DIRECT))?);
    assert_related("flat direct", &flat(FLAT_CMP, 10, &t(DIRECT))?);
    // All three together.
    assert_related("deep helper", &deep(CMP, &t(HELPER_ASSERT))?);
    assert_related("flat helper", &flat(FLAT_CMP, 10, &t(HELPER_ASSERT))?);
    assert_related("flat helper eq", &flat(FLAT_CMP, 10, &t(HELPER_EQ))?);
    Ok(())
}

#[test]
fn helper_borne_reach_is_never_stronger_than_the_same_call_in_the_test_body() -> Result<(), String>
{
    for (helper, direct) in [
        (
            "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v) == true); }\n#[test]\nfn test_basic() { assert_match(&Req{v:1}, 2); }\n",
            "use hb::Req;\n#[test]\nfn test_basic() { let r = Req{v:1}; assert!(r.matches(2) == true); }\n",
        ),
        (
            "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert_ne!(req.matches(v), false); }\n#[test]\nfn test_basic() { assert_match(&Req{v:1}, 2); }\n",
            "use hb::Req;\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_ne!(r.matches(2), false); }\n",
        ),
    ] {
        let borne = deep("", &[("tests/t.rs", helper)])?;
        let written = deep("", &[("tests/t.rs", direct)])?;
        assert_eq!(
            borne.class,
            written.class,
            "{} vs {}",
            describe(&borne),
            describe(&written)
        );
        assert!(
            !matches!(
                borne.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{}",
            describe(&borne)
        );
    }
    Ok(())
}

#[test]
fn helper_parameter_of_another_type_never_relates_the_entry_of_the_owners_type()
-> Result<(), String> {
    // (a) `&Cmp` calls `Cmp::matches`; the owner sits under `Req::matches`.
    assert_unrelated(
        "&Cmp parameter",
        &deep(
            CMP,
            &t(
                "use hb::{Cmp, Req};\nfn assert_match(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Cmp{v:1}; assert_match(&c, 2); }\n",
            ),
        )?,
    );
    // The test's own `req: Req` shares the helper parameter's name, never its type.
    assert_unrelated(
        "name collision with a test local",
        &deep(
            CMP,
            &t(
                "use hb::{Cmp, Req};\nfn assert_match(req: &Cmp, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let req = Req{v:1}; let c = Cmp{v:1}; assert_match(&c, 2); let _ = req; }\n",
            ),
        )?,
    );
    assert_unrelated(
        "&Cmp parameter, same-file owner",
        &flat(
            FLAT_CMP,
            10,
            &t(
                "use hb::{Cmp, Req};\nfn assert_match(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Cmp{v:1}; assert_match(&c, 2); }\n",
            ),
        )?,
    );
    Ok(())
}

#[test]
fn helper_that_never_calls_the_entry_never_relates() -> Result<(), String> {
    // (b) `matches` only in a string and a comment; a sibling call.
    assert_unrelated(
        "string and comment",
        &deep(
            "",
            &t(
                "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(v > req.v, \"req.matches(v) fails\"); } // matches(v)\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
            ),
        )?,
    );
    assert_unrelated(
        "sibling method",
        &deep(
            "",
            &t(
                "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.sibling(v)); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
            ),
        )?,
    );
    Ok(())
}

#[test]
fn test_local_matches_and_the_matches_macro_never_relate() -> Result<(), String> {
    // (c) a test-local `fn matches`, and the `matches!` macro in a helper.
    assert_unrelated(
        "local fn",
        &deep(
            "",
            &t(
                "use hb::Req;\n#[test]\nfn test_basic() { fn matches(_: u32) -> bool { true } assert!(matches(1)); }\n",
            ),
        )?,
    );
    assert_unrelated(
        "matches! macro",
        &deep(
            "",
            &t(
                "fn assert_match(v: Option<u32>) { assert!(matches!(v, Some(_))); }\n#[test]\nfn test_basic() { assert_match(Some(1)); }\n",
            ),
        )?,
    );
    Ok(())
}

#[test]
fn generic_impl_dyn_and_foreign_helper_parameters_never_relate() -> Result<(), String> {
    // (d) the parameter's type is not exactly a workspace type.
    for (label, test) in [
        (
            "generic bound",
            "use hb::Req;\nfn assert_match<T: Sized>(req: &T, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
        ),
        (
            "generic named like the type",
            "use hb::Req;\nfn assert_match<Req>(req: &Req, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = hb::Req{v:1}; assert_match(&r, 2); }\n",
        ),
        (
            "impl Trait",
            "use hb::Req;\nfn assert_match(req: &impl Sized, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
        ),
        (
            "dyn",
            "use hb::Req;\nfn assert_match(req: &dyn Sized, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
        ),
        (
            "type imported from another crate",
            "use other::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req::new(1); assert_match(&r, 2); }\n",
        ),
    ] {
        assert_unrelated(label, &deep("", &t(test))?);
    }
    Ok(())
}

#[test]
fn helper_defined_in_another_file_never_relates() -> Result<(), String> {
    // (e) the facts pass lends only same-file helpers.
    assert_unrelated(
        "tests/util/mod.rs",
        &deep(
            "",
            &[
                (
                    "tests/t.rs",
                    "mod util;\nuse util::assert_match;\nuse hb::Req;\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
                ),
                (
                    "tests/util/mod.rs",
                    "use hb::Req;\npub fn assert_match(req: &Req, v: u32) { assert!(req.matches(v)); }\n",
                ),
            ],
        )?,
    );
    Ok(())
}

#[test]
fn shared_method_name_with_an_unresolved_receiver_never_relates() -> Result<(), String> {
    // (f) two types share `matches`, and the receiver's type is not declared.
    assert_unrelated(
        "direct, closure-built receiver",
        &deep(
            CMP,
            &t(
                "use hb::Req;\n#[test]\nfn test_basic() { let r = (|| Req{v:1})(); assert!(r.matches(2)); }\n",
            ),
        )?,
    );
    assert_unrelated(
        "helper let, closure-built receiver",
        &deep(
            CMP,
            &t(
                "use hb::Req;\nfn assert_match(v: u32) { let r = (|| Req{v:1})(); assert!(r.matches(v)); }\n#[test]\nfn test_basic() { assert_match(2); }\n",
            ),
        )?,
    );
    assert_unrelated(
        "helper let, function-return receiver",
        &deep(
            CMP,
            &t(
                "use hb::Req;\nfn make() -> Req { Req{v:1} }\nfn assert_match(v: u32) { let r = make(); assert!(r.matches(v)); }\n#[test]\nfn test_basic() { assert_match(2); }\n",
            ),
        )?,
    );
    // A free function of the shared name is not an inherent method.
    assert_unrelated(
        "free fn shares the name",
        &deep("pub fn matches(x: u32) -> bool { x > 0 }\n", &t(DIRECT))?,
    );
    Ok(())
}

#[test]
fn helper_parameter_of_a_qualified_foreign_type_never_relates() -> Result<(), String> {
    // The workspace declares a `Path` whose method name the standard `Path`
    // shares. A helper parameter spelled `std::path::Path` is the foreign
    // type: its last path segment alone is not the workspace type.
    const PATH_LIB: &str = "pub struct Path { pub v: u32 }\nimpl Path {\n    pub fn starts_with(&self, x: &str) -> bool { inner(self, x.len() as u32) }\n}\nfn inner(r: &Path, x: u32) -> bool {\n    if x >= r.v { return true; }\n    false\n}\n";
    for (label, test) in [
        (
            "borrowed qualified parameter",
            "fn check(p: &std::path::Path) { assert!(p.starts_with(\"abc\")); }\n#[test]\nfn test_basic() { check(std::path::Path::new(\"abc\")); }\n",
        ),
        (
            "mutably borrowed qualified parameter",
            "fn check(p: &mut std::path::Path) { assert!(p.starts_with(\"abc\")); }\n#[test]\nfn test_basic() { check(&mut *std::path::PathBuf::from(\"abc\")); }\n",
        ),
        (
            "by-value parameter qualified by another crate",
            "fn check(p: camino::Path) { assert!(p.starts_with(\"abc\")); }\n#[test]\nfn test_basic() { check(camino::Path::new(\"abc\")); }\n",
        ),
    ] {
        assert_unrelated(label, &flat(PATH_LIB, 6, &t(test))?);
    }
    // Premise: the same crate relates a helper whose parameter is the
    // workspace type, so the controls above are refused by the qualifier.
    assert_related(
        "workspace Path parameter",
        &flat(
            PATH_LIB,
            6,
            &t(
                "use hb::Path;\nfn check(p: &Path) { assert!(p.starts_with(\"abc\")); }\n#[test]\nfn test_basic() { let p = Path{v:1}; check(&p); }\n",
            ),
        )?,
    );
    Ok(())
}

#[test]
fn shared_method_name_on_one_type_twice_never_relates() -> Result<(), String> {
    // Two inherent `matches` for the one type: not unique for the type.
    assert_unrelated(
        "second impl block of the same type",
        &deep(
            "impl Req {\n    pub fn matches(&self, x: u32) -> bool { x == 0 }\n}\n",
            &t(DIRECT),
        )?,
    );
    Ok(())
}

#[test]
fn method_owner_helper_borne_call_reads_the_same_as_the_call_in_the_test_body() -> Result<(), String>
{
    // The owner is `Req::matches` itself, so the entry is the owner and the
    // existing name-token link applies to a receiver call of that name, for
    // either type, written in the body (a pre-existing, wider reading than the
    // entry route's; #18352). A helper-borne call reads exactly like it and no
    // stronger.
    let run = |test: &'static str| -> Result<Finding, String> {
        Repo::create(
            &[("src/lib.rs", METHOD_OWNER_CMP), ("tests/t.rs", test)],
            "src/lib.rs",
            5,
            "        if x > self.v { return true; }",
        )?
        .finding()
    };
    for (label, helper, direct) in [
        (
            "other type",
            "use hb::{Cmp, Req};\nfn assert_match(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Cmp{v:1}; assert_match(&c, 2); let _ = Req{v:1}; }\n",
            "use hb::{Cmp, Req};\n#[test]\nfn test_basic() { let c = Cmp{v:1}; assert!(c.matches(2)); let _ = Req{v:1}; }\n",
        ),
        (
            "owner type",
            "use hb::{Cmp, Req};\nfn assert_match(c: &Req, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Req{v:1}; assert_match(&c, 2); let _ = Cmp{v:1}; }\n",
            "use hb::{Cmp, Req};\n#[test]\nfn test_basic() { let c = Req{v:1}; assert!(c.matches(2)); let _ = Cmp{v:1}; }\n",
        ),
    ] {
        let borne = run(helper)?;
        let written = run(direct)?;
        assert_eq!(borne.class, written.class, "{label}: {}", describe(&borne));
        assert!(
            !matches!(
                borne.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{label}: {}",
            describe(&borne)
        );
    }
    Ok(())
}

const TWO_TYPES_LIB: &str = "mod eval;\npub struct Req { pub v: u32 }\npub struct Cmp { pub v: u32 }\npub struct Other { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool { eval::matches_req(self, x) }\n}\nimpl Cmp {\n    pub fn matches(&self, x: u32) -> bool { eval::matches_comparator(self, x) }\n}\nimpl Other {\n    pub fn matches(&self, x: u32) -> bool { x == self.v }\n}\n";
const TWO_CALLERS_EVAL: &str = "use crate::{Cmp, Req};\npub(crate) fn matches_req(r: &Req, x: u32) -> bool { matches_impl(r.v, x) }\npub(crate) fn matches_comparator(c: &Cmp, x: u32) -> bool { matches_impl(c.v, x) }\nfn matches_impl(v: u32, x: u32) -> bool { matches_caret(v, x) }\nfn matches_caret(v: u32, x: u32) -> bool {\n    if x >= v { return true; }\n    false\n}\n";

fn two_callers(test: &'static str) -> Result<Finding, String> {
    Repo::create(
        &[
            ("src/lib.rs", TWO_TYPES_LIB),
            ("src/eval.rs", TWO_CALLERS_EVAL),
            ("tests/t.rs", test),
        ],
        "src/eval.rs",
        6,
        "    if x > v { return true; }",
    )?
    .finding()
}

#[test]
fn two_callers_entered_through_shared_name_methods_are_told_apart_by_receiver_type()
-> Result<(), String> {
    // The semver shape: `matches_impl` has two callers, each entered through
    // an inherent `matches` of a different type, and a third type shares the
    // name without leading to the owner. A caller counts as reached only
    // when the test's receiver is typed as that method's own type.
    for (label, test) in [
        (
            "helper over the first type",
            "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req{v:1}; assert_match(&r, 2); }\n",
        ),
        (
            "helper over the second type",
            "use hb::Cmp;\nfn assert_match(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Cmp{v:1}; assert_match(&c, 2); }\n",
        ),
        (
            "test body over the first type",
            "use hb::Req;\n#[test]\nfn test_basic() { let r = Req{v:1}; assert!(r.matches(2)); }\n",
        ),
    ] {
        assert_related(label, &two_callers(test)?);
    }
    for (label, test) in [
        (
            "helper over a third type that does not lead to the owner",
            "use hb::Other;\nfn assert_match(o: &Other, v: u32) { assert!(o.matches(v)); }\n#[test]\nfn test_basic() { let o = Other{v:1}; assert_match(&o, 2); }\n",
        ),
        (
            "receiver type not declared",
            "use hb::Req;\nfn assert_match(v: u32) { let r = (|| Req{v:1})(); assert!(r.matches(v)); }\n#[test]\nfn test_basic() { assert_match(2); }\n",
        ),
        (
            "both types entered in one test is ambiguous",
            "use hb::{Cmp, Req};\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v)); }\nfn assert_cmp(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { assert_match(&Req{v:1}, 2); assert_cmp(&Cmp{v:1}, 2); }\n",
        ),
    ] {
        assert_unrelated(label, &two_callers(test)?);
    }
    Ok(())
}
