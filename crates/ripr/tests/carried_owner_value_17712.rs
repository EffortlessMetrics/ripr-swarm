//! End-to-end controls for #17712: the identity gate (#12010) credits an
//! assertion whose compared operand holds the value of a call that resolves
//! to the changed owner, and nothing beside it.
//!
//! Ground truth for every row (cargo test on both versions of the changed
//! line): a `CREDITED` test fails on the old line; a `REFUSED` test passes on
//! both, because the asserted value comes from a same-named rival, a rebound
//! name, or an expression that hides the difference.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One changed line in a library: `new` replaced `old`.
struct Change {
    lib: &'static str,
    old: &'static str,
    new: &'static str,
    family: &'static str,
}

/// `(name, items beside the owner, test-module head, test body)`.
type Row = (&'static str, &'static str, &'static str, &'static str);

const SUPER: &str = "use super::*;";

fn class_of(change: &Change, row: &Row) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let (_, items, head, body) = row;
    let source = format!(
        "{}{items}\n#[cfg(test)]\nmod tests {{\n    {head}\n\n    #[test]\n    fn boundary() {{\n        {body}\n    }}\n}}\n",
        change.lib
    );
    if source.matches(change.new).count() != 1 {
        return Err("the changed line must be spelled once".to_string());
    }
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-carried-owner-value-{}-{sequence}",
            std::process::id()
        )),
    };
    std::fs::create_dir_all(repo.root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(repo.root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &source)?;
    let count = source.lines().count();
    let hunk = source
        .lines()
        .map(|line| {
            if line.contains(change.new) {
                format!("-{}\n+{line}\n", line.replace(change.new, change.old))
            } else {
                format!(" {line}\n")
            }
        })
        .collect::<String>();
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    let mut classes = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == change.family)
        .map(|finding| finding.class);
    match (classes.next(), classes.next()) {
        (Some(class), None) => Ok(class),
        (first, _) => Err(format!(
            "expected one {} finding, first {first:?}",
            change.family
        )),
    }
}

/// Every row reads `exposed` exactly when `credited`; all misses are listed.
fn assert_rows(change: &Change, credited: bool, rows: &[Row]) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let class = class_of(change, row).map_err(|error| format!("{}: {error}", row.0))?;
        if (class == ExposureClass::Exposed) != credited {
            wrong.push(format!("{}: {class:?}", row.0));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("credited = {credited} expected: {wrong:#?}"))
    }
}

const FREE: Change = Change {
    lib: "pub fn price(x: u32) -> u32 {\n    if x >= 100 { x - 10 } else { x }\n}\n",
    old: "x > 100",
    new: "x >= 100",
    family: "predicate",
};

/// A module with a function of the owner's name and one of another name, both
/// giving the asserted value on every version.
const RIVAL: &str = "pub mod rival {\n    pub fn price(x: u32) -> u32 { x - 10 }\n    pub fn cost(x: u32) -> u32 { x - 10 }\n}\n";
const OTHER: &str = "pub fn other(x: u32) -> u32 { if x > 50 { x - 10 } else { x } }\n";
const CHECK: &str =
    "use super::*;\n    fn check(got: u32, want: u32) {\n        assert_eq!(got, want);\n    }";
const ID: &str = "use super::*;\n    fn id(v: u32) -> u32 { v }";

#[test]
fn an_operand_that_holds_the_free_owners_value_is_credited() -> Result<(), String> {
    assert_rows(
        &FREE,
        true,
        &[
            ("call", "", SUPER, "assert_eq!(price(100), 90);"),
            (
                "local",
                "",
                SUPER,
                "let got = price(100);\n        assert_eq!(got, 90);",
            ),
            ("arithmetic", "", SUPER, "assert_eq!(price(100) + 1, 91);"),
            ("tuple", "", SUPER, "assert_eq!((price(100), 1), (90, 1));"),
            (
                "format",
                "",
                SUPER,
                "assert_eq!(format!(\"{}\", price(100)), \"90\");",
            ),
            (
                "vec of a local",
                "",
                SUPER,
                "let got = price(100);\n        assert_eq!(vec![got], vec![90]);",
            ),
            (
                "plain block",
                "",
                SUPER,
                "let got = { price(100) };\n        assert_eq!(got, 90);",
            ),
            (
                "match arm",
                "",
                SUPER,
                "let got = price(100);\n        match Some(1) {\n            Some(_) => assert_eq!(got, 90),\n            None => panic!(),\n        }",
            ),
            (
                "forwarding helper",
                "",
                ID,
                "assert_eq!(id(price(100)), 90);",
            ),
            ("asserting helper", "", CHECK, "check(price(100), 90);"),
            (
                "asserting helper, two calls",
                "",
                CHECK,
                "check(price(100), 90);\n        check(price(5), 5);",
            ),
            (
                "asserting helper beside another function",
                OTHER,
                CHECK,
                "check(price(100), 90);\n        check(other(5), 5);",
            ),
            (
                "module re-export",
                "pub mod sub { pub use super::price; }\n",
                "use crate::sub::price;",
                "assert_eq!(price(100), 90);",
            ),
            (
                "module glob re-export",
                "pub mod sub { pub use super::*; }\n",
                "use crate::sub::price;",
                "assert_eq!(price(100), 90);",
            ),
        ],
    )
}

#[test]
fn a_rival_of_the_free_owners_name_is_refused() -> Result<(), String> {
    assert_rows(
        &FREE,
        false,
        &[
            (
                "other function",
                OTHER,
                SUPER,
                "let _ = price(100);\n        assert_eq!(other(100), 90);",
            ),
            (
                "path",
                RIVAL,
                SUPER,
                "let _ = price(100);\n        assert_eq!(super::rival::price(100), 90);",
            ),
            (
                "module import",
                RIVAL,
                "use super::rival::price;",
                "let _ = super::price(100);\n        assert_eq!(price(100), 90);",
            ),
            (
                "cfg-gated import",
                RIVAL,
                "#[cfg(any())]\n    use super::price;\n    #[cfg(not(any()))]\n    use super::rival::price;",
                "let _ = super::price(100);\n        assert_eq!(price(100), 90);",
            ),
            (
                "block import",
                RIVAL,
                SUPER,
                "let _ = price(100);\n        { use super::rival::price; assert_eq!(price(100), 90); }",
            ),
            (
                "block glob",
                RIVAL,
                SUPER,
                "let _ = price(100);\n        { use super::rival::*; assert_eq!(price(100), 90); }",
            ),
            (
                "block rename",
                RIVAL,
                SUPER,
                "let _ = price(100);\n        { use super::rival::cost as price; assert_eq!(price(100), 90); }",
            ),
            (
                "block import in the operand",
                RIVAL,
                SUPER,
                "let _ = price(100);\n        let got = { use super::rival::price; price(100) };\n        assert_eq!(got, 90);",
            ),
            (
                "swapped re-export",
                "pub mod sub { pub use super::rival::price; }\npub mod rival { pub fn price(x: u32) -> u32 { x - 10 } }\n",
                "use crate::sub::price;",
                "let _ = crate::price(100);\n        assert_eq!(price(100), 90);",
            ),
            (
                "nested fn",
                "",
                "",
                "let _ = super::price(100);\n        fn price(x: u32) -> u32 { x - 10 }\n        assert_eq!(price(100), 90);",
            ),
            (
                "closure",
                "",
                "",
                "let _ = super::price(100);\n        let price = |x: u32| x - 10;\n        assert_eq!(price(100), 90);",
            ),
            (
                "closure in the operand",
                "",
                SUPER,
                "let _ = price(100);\n        assert_eq!({ let price = |_x: u32| 90; price(100) }, 90);",
            ),
            (
                "method",
                "pub struct Shop;\nimpl Shop {\n    pub fn price(&self, x: u32) -> u32 { x - 10 }\n}\n",
                SUPER,
                "let _ = price(100);\n        assert_eq!(Shop.price(100), 90);",
            ),
        ],
    )
}

#[test]
fn a_rebound_name_or_a_hidden_difference_is_refused() -> Result<(), String> {
    assert_rows(
        &FREE,
        false,
        &[
            (
                "reassigned",
                "",
                SUPER,
                "let mut got = price(100);\n        got = 90;\n        assert_eq!(got, 90);",
            ),
            (
                "shadowed",
                "",
                SUPER,
                "let got = price(100);\n        let _ = got;\n        let got = 90;\n        assert_eq!(got, 90);",
            ),
            (
                "shadowed in a loop",
                "",
                SUPER,
                "for got in [price(100)] {\n            let _ = got;\n            let got = 90;\n            assert_eq!(got, 90);\n        }",
            ),
            (
                "shadowed by an arm",
                "",
                SUPER,
                "let got = price(100);\n        let _ = got;\n        match Some(90) {\n            Some(got) => assert_eq!(got, 90),\n            None => panic!(),\n        }",
            ),
            (
                "cfg-gated binding",
                "",
                SUPER,
                "#[cfg(any())]\n        let got = price(100);\n        #[cfg(not(any()))]\n        let got = 90;\n        let _ = price(100);\n        assert_eq!(got, 90);",
            ),
            (
                "both sides",
                "",
                SUPER,
                "let want = price(100);\n        assert_eq!(price(100), want);",
            ),
            (
                "helper given both sides",
                "",
                CHECK,
                "check(price(100), price(100));",
            ),
            (
                "helper given another value",
                OTHER,
                CHECK,
                "let _ = price(100);\n        check(other(100), 90);",
            ),
            (
                "helper ignores its argument",
                "",
                "use super::*;\n    fn id(_v: u32) -> u32 { 90 }",
                "assert_eq!(id(price(100)), 90);",
            ),
            (
                "cfg-gated helper",
                "",
                "use super::*;\n    #[cfg(any())]\n    fn id(v: u32) -> u32 { v }\n    #[cfg(not(any()))]\n    fn id(_v: u32) -> u32 { 90 }",
                "assert_eq!(id(price(100)), 90);",
            ),
            ("times zero", "", SUPER, "assert_eq!(price(100) * 0, 0);"),
            (
                "divided away",
                "",
                SUPER,
                "assert_eq!(price(100) / 1000, 0);",
            ),
            ("clamped", "", SUPER, "assert_eq!(price(100).min(5), 5);"),
            (
                "other tuple field",
                "",
                SUPER,
                "assert_eq!((90, price(100)).0, 90);",
            ),
            ("length", "", SUPER, "assert_eq!([price(100)].len(), 1);"),
            (
                "wildcard pattern",
                "",
                SUPER,
                "let got = price(100);\n        assert!(matches!(got, _));",
            ),
            (
                "wide pattern",
                "",
                SUPER,
                "let got = price(100);\n        assert!(matches!(got, 0..=1000));",
            ),
        ],
    )
}

/// A standard-library item of the owner's name, imported directly, by glob or
/// through one of the crate's own modules.
#[test]
fn a_standard_function_of_the_owners_name_is_refused() -> Result<(), String> {
    let change = Change {
        lib: "pub fn max(a: u32, b: u32) -> u32 {\n    if a >= b { a } else { b + 1 }\n}\n",
        old: "a > b",
        new: "a >= b",
        family: "predicate",
    };
    const CALL: &str = "assert_eq!(max(5, 5), 5);";
    assert_rows(
        &change,
        false,
        &[
            ("import", "", "use std::cmp::max;", CALL),
            ("glob", "", "use std::cmp::*;", CALL),
            (
                "import beside the owner",
                "",
                "use std::cmp::max;",
                "let _ = crate::max(5, 5);\n        assert_eq!(max(5, 5), 5);",
            ),
            (
                "re-export",
                "pub mod sub { pub use std::cmp::max; }\n",
                "use crate::sub::max;",
                CALL,
            ),
            (
                "block import",
                "",
                SUPER,
                "let _ = max(5, 5);\n        let got = { use std::cmp::max; max(5, 5) };\n        assert_eq!(got, 5);",
            ),
        ],
    )?;
    assert_rows(
        &change,
        true,
        &[
            ("own import", "", "use crate::max;", CALL),
            (
                "own re-export",
                "pub mod sub { pub use crate::max; }\n",
                "use crate::sub::max;",
                CALL,
            ),
        ],
    )
}

const TAX: Change = Change {
    lib: "pub fn tax(amount: i32) -> i32 {\n    amount - 10\n}\n",
    old: "amount - 5",
    new: "amount - 10",
    family: "return_value",
};

/// A return-value edit is confirmed by the operand that holds the value, not
/// by a word both sides of the edit share.
#[test]
fn a_changed_return_value_is_confirmed_by_the_operand_that_holds_it() -> Result<(), String> {
    assert_rows(
        &TAX,
        true,
        &[
            (
                "local",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(amount, 90);",
            ),
            (
                "one-value pattern",
                "",
                SUPER,
                "let amount = tax(100);\n        assert!(matches!(amount, 90));",
            ),
            (
                "vec",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(vec![amount], vec![90]);",
            ),
            (
                "format",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(format!(\"{}\", amount), \"90\");",
            ),
        ],
    )?;
    assert_rows(
        &TAX,
        false,
        &[
            (
                "same word, own value",
                "",
                SUPER,
                "let _ = tax(100);\n        let amount = 90;\n        assert_eq!(amount, 90);",
            ),
            (
                "same word, other function",
                OTHER_TAX,
                SUPER,
                "let _ = tax(100);\n        let amount = other(100);\n        assert_eq!(amount, 90);",
            ),
            (
                "closure parameter",
                "",
                SUPER,
                "let amount = tax(100);\n        let _ = amount;\n        let check = |amount: i32| assert_eq!(amount, 90);\n        check(90);",
            ),
            (
                "shadowed",
                "",
                SUPER,
                "let amount = tax(100);\n        let amount = amount * 0 + 90;\n        assert_eq!(amount, 90);",
            ),
            (
                "times zero",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(amount * 0, 0);",
            ),
            (
                "sign only",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(amount.signum(), 1);",
            ),
            (
                "both sides",
                "",
                SUPER,
                "let amount = tax(100);\n        assert_eq!(amount, tax(100));",
            ),
            (
                "two values",
                "",
                SUPER,
                "let amount = tax(100);\n        assert!(matches!(amount, 90 | 95));",
            ),
            (
                "guarded binding",
                "",
                SUPER,
                "let amount = tax(100);\n        assert!(matches!(amount, n if n > 0));",
            ),
        ],
    )
}

const OTHER_TAX: &str = "pub fn other(a: i32) -> i32 { a - 10 }\n";

const TRAIT_IMPL: Change = Change {
    lib: "pub trait Size {\n    fn size(&self, n: u32) -> u32;\n}\npub struct A;\npub struct B;\nimpl Size for A {\n    fn size(&self, n: u32) -> u32 {\n        if n >= 100 { n - 10 } else { n }\n    }\n}\nimpl Size for B {\n    fn size(&self, n: u32) -> u32 { n - 10 }\n}\n",
    old: "n > 100",
    new: "n >= 100",
    family: "predicate",
};

#[test]
fn a_trait_method_is_credited_on_the_owners_receiver_only() -> Result<(), String> {
    assert_rows(
        &TRAIT_IMPL,
        true,
        &[
            ("receiver", "", SUPER, "assert_eq!(A.size(100), 90);"),
            (
                "bound receiver",
                "",
                SUPER,
                "let a = A;\n        assert_eq!(a.size(100), 90);",
            ),
            (
                "bound result",
                "",
                SUPER,
                "let got = A.size(100);\n        assert_eq!(got, 90);",
            ),
        ],
    )?;
    assert_rows(
        &TRAIT_IMPL,
        false,
        &[
            (
                "other impl beside",
                "",
                SUPER,
                "let _ = A.size(100);\n        assert_eq!(B.size(100), 90);",
            ),
            (
                "shadowed receiver",
                "",
                SUPER,
                "let a = A;\n        let _ = a.size(100);\n        let a = B;\n        assert_eq!(a.size(100), 90);",
            ),
            (
                "receiver shadowed in a block",
                "",
                SUPER,
                "let a = A;\n        let _ = a.size(100);\n        { let a = B; assert_eq!(a.size(100), 90); }",
            ),
            (
                "renamed rival",
                "",
                "use super::{B as A, Size};",
                "let _ = super::A.size(100);\n        assert_eq!(A.size(100), 90);",
            ),
            (
                "other impl by path",
                "",
                SUPER,
                "let _ = A.size(100);\n        assert_eq!(Size::size(&B, 100), 90);",
            ),
            (
                "inherent rival",
                "impl A {\n    pub fn size(&self, n: u32) -> u32 { n - 10 }\n}\n",
                SUPER,
                "let _ = Size::size(&A, 100);\n        assert_eq!(A.size(100), 90);",
            ),
        ],
    )
}

#[test]
fn a_trait_default_is_credited_on_a_type_that_keeps_it() -> Result<(), String> {
    let change = Change {
        lib: "pub trait Size {\n    fn size(&self, n: u32) -> u32 {\n        if n >= 100 { n - 10 } else { n }\n    }\n}\npub struct A;\npub struct B;\nimpl Size for A {}\nimpl Size for B {\n    fn size(&self, n: u32) -> u32 { n - 10 }\n}\n",
        old: "n > 100",
        new: "n >= 100",
        family: "predicate",
    };
    assert_rows(
        &change,
        true,
        &[
            ("receiver", "", SUPER, "assert_eq!(A.size(100), 90);"),
            (
                "bound receiver",
                "",
                SUPER,
                "let a = A;\n        assert_eq!(a.size(100), 90);",
            ),
        ],
    )?;
    assert_rows(
        &change,
        false,
        &[
            (
                "override beside",
                "",
                SUPER,
                "let _ = A.size(100);\n        assert_eq!(B.size(100), 90);",
            ),
            (
                "dyn override",
                "",
                SUPER,
                "let _ = A.size(100);\n        let b: &dyn Size = &B;\n        assert_eq!(b.size(100), 90);",
            ),
            (
                "generic override",
                "",
                SUPER,
                "fn go<T: Size>(t: T) -> u32 { t.size(100) }\n        let _ = A.size(100);\n        assert_eq!(go(B), 90);",
            ),
            (
                "inherent rival",
                "impl A {\n    pub fn size(&self, n: u32) -> u32 { n - 10 }\n}\n",
                SUPER,
                "let _ = Size::size(&A, 100);\n        assert_eq!(A.size(100), 90);",
            ),
        ],
    )
}

#[test]
fn an_associated_function_is_credited_on_the_owners_type_only() -> Result<(), String> {
    let change = Change {
        lib: "pub struct A;\npub struct B;\nimpl A {\n    pub fn cost(n: u32) -> u32 {\n        if n >= 100 { n - 10 } else { n }\n    }\n}\nimpl B {\n    pub fn cost(n: u32) -> u32 { n - 10 }\n}\n",
        old: "n > 100",
        new: "n >= 100",
        family: "predicate",
    };
    assert_rows(
        &change,
        true,
        &[
            ("path", "", SUPER, "assert_eq!(A::cost(100), 90);"),
            (
                "bound result",
                "",
                SUPER,
                "let got = A::cost(100);\n        assert_eq!(got, 90);",
            ),
        ],
    )?;
    assert_rows(
        &change,
        false,
        &[
            (
                "other type beside",
                "",
                SUPER,
                "let _ = A::cost(100);\n        assert_eq!(B::cost(100), 90);",
            ),
            (
                "other type through a trait",
                "pub trait Make {\n    fn cost(n: u32) -> u32;\n}\nimpl Make for B {\n    fn cost(n: u32) -> u32 { n - 10 }\n}\n",
                SUPER,
                "let _ = A::cost(100);\n        assert_eq!(<B as Make>::cost(100), 90);",
            ),
            (
                "renamed rival",
                "",
                "use super::B as A;",
                "let _ = super::A::cost(100);\n        assert_eq!(A::cost(100), 90);",
            ),
            (
                "renamed in a block",
                "",
                SUPER,
                "let _ = A::cost(100);\n        { use super::B as A; assert_eq!(A::cost(100), 90); }",
            ),
            (
                "local type",
                "",
                SUPER,
                "let _ = A::cost(100);\n        { struct A; impl A { fn cost(x: u32) -> u32 { x - 10 } } assert_eq!(A::cost(100), 90); }",
            ),
        ],
    )
}

/// An operator keeps the reading of its own observer (RIPR-SPEC-0240), which
/// also asks whether the operands tell the two versions apart.
#[test]
fn an_operator_keeps_the_reading_of_its_own_observer() -> Result<(), String> {
    let change = Change {
        lib: "#[derive(Debug, PartialEq, Clone, Copy)]\npub struct M(pub i64);\nimpl std::ops::Add for M {\n    type Output = M;\n    fn add(self, o: M) -> M {\n        M(self.0 + o.0)\n    }\n}\n#[derive(Debug, PartialEq, Clone, Copy)]\npub struct K(pub i64);\nimpl std::ops::Add for K {\n    type Output = K;\n    fn add(self, o: K) -> K {\n        K(o.0 + self.0)\n    }\n}\n",
        old: "M(o.0 - self.0)",
        new: "M(self.0 + o.0)",
        family: "return_value",
    };
    let class = |body| class_of(&change, &("operator", "", SUPER, body));
    for (body, refused) in [
        (
            "let _ = M(2) + M(3);\n        assert_eq!(K(2) + K(3), K(5));",
            true,
        ),
        ("let _ = M(2) + M(3);\n        assert_eq!(2 + 3, 5);", true),
        (
            "use std::ops::Add;\n        let _ = M(2).add(M(3));\n        assert_eq!(2 + 3, 5);",
            true,
        ),
        ("assert_eq!(M(0) + M(3), M(3));", true),
        ("assert_eq!(M(2) + M(3), M(5));", false),
    ] {
        match class(body) {
            Ok(found) if (found != ExposureClass::Exposed) == refused => {}
            found => return Err(format!("{body}: {found:?}")),
        }
    }
    Ok(())
}

const WRAPPED: Change = Change {
    lib: "pub fn over(q: u32) -> u32 {\n    if q >= 100 { q - 10 } else { q }\n}\n",
    old: "if q > 100",
    new: "if q >= 100",
    family: "predicate",
};

const WRAPPER: &str = "pub fn w(q: u32) -> u32 {\n    over(q)\n}\n";

/// `w` returns the changed function's result untouched, so an operand that
/// holds `w`'s value holds the change.
#[test]
fn an_operand_that_holds_a_forwarding_wrappers_value_is_credited() -> Result<(), String> {
    let rows: &[Row] = &[
        (
            "some",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "ok",
            WRAPPER,
            SUPER,
            "assert_eq!(Ok::<u32, ()>(w(100)), Ok(90));",
        ),
        ("tuple", WRAPPER, SUPER, "assert_eq!((w(100), 7), (90, 7));"),
        (
            "tuple_pos",
            WRAPPER,
            SUPER,
            "assert_eq!((w(100), 7).0, 90);",
        ),
        ("arr", WRAPPER, SUPER, "assert_eq!([w(100), 7][0], 90);"),
        ("cast", WRAPPER, SUPER, "assert_eq!(w(100) as u64, 90);"),
        (
            "u64from",
            WRAPPER,
            SUPER,
            "assert_eq!(u64::from(w(100)), 90);",
        ),
        (
            "strg",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).to_string(), \"90\");",
        ),
        (
            "fmt",
            WRAPPER,
            SUPER,
            "assert_eq!(format!(\"{}\", w(100)), \"90\");",
        ),
        (
            "two_hops",
            "fn i(q: u32) -> u32 {\n    over(q)\n}\npub fn w(q: u32) -> u32 {\n    i(q)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "mid_hop",
            "pub fn i(q: u32) -> u32 {\n    over(q)\n}\npub fn w(q: u32) -> u32 {\n    i(q)\n}\n",
            SUPER,
            "assert_eq!(Some(i(100)), Some(90));",
        ),
        (
            "method",
            "pub struct M;\nimpl M {\n    pub fn w(&self, q: u32) -> u32 {\n        over(q)\n    }\n}\n",
            SUPER,
            "let m = M;\n        assert_eq!(Some(m.w(100)), Some(90));",
        ),
        (
            "p_shift_arg",
            "pub fn w(q: u32) -> u32 {\n    over(q + 1)\n}\n",
            SUPER,
            "assert_eq!(Some(w(99)), Some(90));",
        ),
        ("plus1", WRAPPER, SUPER, "assert_eq!(w(100) + 1, 91);"),
        (
            "plus_letlet",
            WRAPPER,
            SUPER,
            "let z = 1;\n        let y = z + 1;\n        assert_eq!(w(100) + y, 92);",
        ),
        (
            "plus_const",
            WRAPPER,
            SUPER,
            "const Z: u32 = 1;\n        assert_eq!(w(100) + Z, 91);",
        ),
        (
            "minus_paren",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100) - (2 + 3), 85);",
        ),
        (
            "mut_ok",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        a += 90;\n        assert_eq!(Some(w(100)), Some(a));",
        ),
        (
            "mut_loop",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        for _ in 0..90 {\n            a = a + 1;\n        }\n        assert_eq!((w(100), 1), (a, 1));",
        ),
    ];
    assert_rows(&WRAPPED, true, rows)
}

/// A hidden difference (`m_`), the value on both sides (`let_`, `mut_`,
/// `lpush`), a same-named rival of the wrapper (`r_`) and a
/// wrapper that does not hand the result back (`n_`).
#[test]
fn a_wrapper_call_that_does_not_show_the_change_is_refused() -> Result<(), String> {
    let rows: &[Row] = &[
        (
            "m_some_is",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100)).is_some(), true);",
        ),
        ("m_tuple1", WRAPPER, SUPER, "assert_eq!((w(100), 7).1, 7);"),
        ("m_arr1", WRAPPER, SUPER, "assert_eq!([w(100), 7][1], 7);"),
        (
            "m_mul",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100) * 0), Some(0));",
        ),
        (
            "m_if",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(if w(100) > 1 { 1 } else { 2 }), Some(1));",
        ),
        (
            "m_other_input",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(50)), Some(50));",
        ),
        (
            "m_beside",
            WRAPPER,
            SUPER,
            "let _ = w(100);\n        assert_eq!(Some(w(50)), Some(50));",
        ),
        (
            "m_beside2",
            WRAPPER,
            SUPER,
            "assert_eq!((w(50), 100), (50, 100));",
        ),
        (
            "m_self",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100)), Some(w(100)));",
        ),
        (
            "m_owner_side",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100)), Some(over(100)));",
        ),
        (
            "m_unwrap_or",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100)).map(|_| 1), Some(1));",
        ),
        (
            "r_local_fn",
            WRAPPER,
            SUPER,
            "fn w(q: u32) -> u32 {\n            q - 10\n        }\n        let _ = super::w(100);\n        assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "r_closure",
            WRAPPER,
            SUPER,
            "let _ = w(100);\n        let w = |q: u32| q - 10;\n        assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "r_import",
            "pub fn w(q: u32) -> u32 {\n    over(q)\n}\npub mod other {\n    pub fn w(q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            "use crate::other::w;",
            "let _ = crate::w(100);\n        assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "r_import_as",
            "pub fn w(q: u32) -> u32 {\n    over(q)\n}\npub mod other {\n    pub fn z(q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            "use crate::other::z as w;",
            "let _ = crate::w(100);\n        assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "r_block_import",
            "pub fn w(q: u32) -> u32 {\n    over(q)\n}\npub mod other {\n    pub fn z(q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            SUPER,
            "let _ = w(100);\n        {\n            use crate::other::z as w;\n            assert_eq!(Some(w(100)), Some(90));\n        }",
        ),
        (
            "r_method_other",
            "pub struct M;\nimpl M {\n    pub fn w(&self, q: u32) -> u32 {\n        over(q)\n    }\n}\npub struct N;\nimpl N {\n    pub fn w(&self, q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            SUPER,
            "let _ = M.w(100);\n        let n = N;\n        assert_eq!(Some(n.w(100)), Some(90));",
        ),
        (
            "r_assoc_other",
            "pub struct M;\nimpl M {\n    pub fn w(q: u32) -> u32 {\n        over(q)\n    }\n}\npub struct N;\nimpl N {\n    pub fn w(q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            SUPER,
            "let _ = M::w(100);\n        assert_eq!(Some(N::w(100)), Some(90));",
        ),
        (
            "r_cfg",
            "#[cfg(not(test))]\npub fn w(q: u32) -> u32 {\n    over(q)\n}\n#[cfg(test)]\npub fn w(q: u32) -> u32 {\n    q - 10\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "r_macro",
            WRAPPER,
            SUPER,
            "macro_rules! w {\n            ($q:expr) => { $q - 10 };\n        }\n        let _ = w(100);\n        assert_eq!(Some(w!(100)), Some(90));",
        ),
        (
            "n_drop",
            "pub fn w(q: u32) -> u32 {\n    let _ = over(q);\n    90\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "n_const_arm",
            "pub fn w(q: u32) -> u32 {\n    if q == 100 { return 90; }\n    over(q)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(90));",
        ),
        (
            "n_mask",
            "pub fn w(q: u32) -> u32 {\n    over(q).min(1)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(1));",
        ),
        (
            "n_const_arg",
            "pub fn w(q: u32) -> u32 {\n    over(50)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(50));",
        ),
        (
            "n_shift_arg",
            "pub fn w(q: u32) -> u32 {\n    over(q + 1)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(91));",
        ),
        (
            "n_rebind",
            "pub fn w(q: u32) -> u32 {\n    let q = q / 2;\n    over(q)\n}\n",
            SUPER,
            "assert_eq!(Some(w(100)), Some(50));",
        ),
        (
            "let_sub",
            WRAPPER,
            SUPER,
            "let a = w(100);\n        assert_eq!(a - w(100), 0);",
        ),
        (
            "let_sub3",
            WRAPPER,
            SUPER,
            "let a = w(100) - 1;\n        assert_eq!(w(100) - a, 1);",
        ),
        (
            "let_div",
            WRAPPER,
            SUPER,
            "let a = w(100);\n        assert_eq!(w(100) / a, 1);",
        ),
        (
            "let_eqside_some",
            WRAPPER,
            SUPER,
            "let a = w(100);\n        assert_eq!(Some(w(100)), Some(a));",
        ),
        (
            "tuple_let",
            WRAPPER,
            SUPER,
            "let a = w(100);\n        assert_eq!((w(100), 1), (a, 1));",
        ),
        (
            "chain_let",
            WRAPPER,
            SUPER,
            "let a = w(100);\n        let b = a;\n        assert_eq!(w(100) - b, 0);",
        ),
        (
            "mut_let",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        a += w(100);\n        assert_eq!(w(100) - a, 0);",
        ),
        (
            "mut_eq",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        a += w(100);\n        assert_eq!(Some(w(100)), Some(a));",
        ),
        (
            "fnlet",
            WRAPPER,
            SUPER,
            "let g = |q| w(q);\n        let a = g(100);\n        assert_eq!(w(100) - a, 0);",
        ),
        (
            "fnother",
            WRAPPER,
            SUPER,
            "fn o() -> u32 {\n            super::w(100)\n        }\n        assert_eq!(w(100) - o(), 0);",
        ),
        (
            "lpush",
            WRAPPER,
            SUPER,
            "let mut v = Vec::new();\n        v.push(w(100));\n        assert_eq!(w(100) - v[0], 0);",
        ),
        (
            "lpush_eq",
            WRAPPER,
            SUPER,
            "let mut v = Vec::new();\n        v.push(w(100));\n        assert_eq!(Some(w(100)), Some(v[0]));",
        ),
        (
            "mul0var",
            WRAPPER,
            SUPER,
            "let z = 0;\n        assert_eq!(w(100) * z, 0);",
        ),
        ("shr", WRAPPER, SUPER, "assert_eq!(w(100) >> 7, 0);"),
    ];
    assert_rows(&WRAPPED, false, rows)
}

/// A method or an operator folds the value, and the operand, evaluated on both
/// versions, still differs (`f_`).
#[test]
fn a_folded_value_that_still_shows_the_change_is_credited() -> Result<(), String> {
    let rows: &[Row] = &[
        ("f_min", WRAPPER, SUPER, "assert_eq!(w(100).min(95), 90);"),
        (
            "f_clamp",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).clamp(1, 95), 90);",
        ),
        ("f_max", WRAPPER, SUPER, "assert_eq!(w(100).max(95), 95);"),
        ("f_pow", WRAPPER, SUPER, "assert_eq!(w(100).pow(1), 90);"),
        ("f_div", WRAPPER, SUPER, "assert_eq!(w(100) / 100, 0);"),
        ("f_rem", WRAPPER, SUPER, "assert_eq!(w(100) % 7, 6);"),
        ("f_cast", WRAPPER, SUPER, "assert_eq!(w(100) as u8, 90);"),
        (
            "f_cmp",
            WRAPPER,
            SUPER,
            "assert_eq!(std::cmp::min(w(100), 95), 90);",
        ),
        (
            "f_some",
            WRAPPER,
            SUPER,
            "assert_eq!(Some(w(100).min(95)), Some(90));",
        ),
        (
            "f_expected_const",
            WRAPPER,
            SUPER,
            "const E: u32 = 80 + 10;\n        assert_eq!(w(100).min(95), E);",
        ),
        (
            "f_expected_lets",
            WRAPPER,
            SUPER,
            "let e = 80;\n        let want = e + 10;\n        assert_eq!(w(100).min(95), want);",
        ),
        (
            "f_expected_string",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).min(95).to_string(), \"90\".to_string());",
        ),
        (
            "f_two_hops",
            "fn i(q: u32) -> u32 {\n    over(q)\n}\npub fn w(q: u32) -> u32 {\n    i(q)\n}\n",
            SUPER,
            "assert_eq!(w(100).min(95), 90);",
        ),
        (
            "f_owner_let",
            "",
            SUPER,
            "let got = over(100);\n        assert_eq!(got.min(95), 90);",
        ),
        ("f_owner_rem", "", SUPER, "assert_eq!(over(100) % 7, 6);"),
        (
            "f_owner_cast",
            "",
            SUPER,
            "assert_eq!(over(100) as u8, 90);",
        ),
    ];
    assert_rows(&WRAPPED, true, rows)
}

/// The fold hides the difference or the test fails on both versions (`m_`), the
/// expected value moves with the
/// change by a route the operand text does not show (`e_`), the call is a
/// rival's (`r_`), or the method is not the standard one (`t_`).
#[test]
fn a_folded_value_that_does_not_show_the_change_is_refused() -> Result<(), String> {
    let rows: &[Row] = &[
        ("m_min", WRAPPER, SUPER, "assert_eq!(w(100).min(1), 1);"),
        (
            "m_clamp",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).clamp(1, 5), 5);",
        ),
        ("m_rem", WRAPPER, SUPER, "assert_eq!(w(100) % 10, 0);"),
        (
            "m_other_input",
            WRAPPER,
            SUPER,
            "let _ = w(100);\n        assert_eq!(w(50).min(95), 50);",
        ),
        (
            "m_neither",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).min(95), 80);",
        ),
        (
            "m_both",
            WRAPPER,
            SUPER,
            "assert_eq!(w(100).min(95), w(100).min(95));",
        ),
        (
            "e_helper",
            WRAPPER,
            SUPER,
            "fn h() -> u32 {\n            super::w(100)\n        }\n        assert_eq!(w(100).min(95), h().min(95));",
        ),
        (
            "e_loop",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        for x in [w(100)] {\n            a = x;\n        }\n        assert_eq!(w(100).min(95), a.min(95));",
        ),
        (
            "e_closure",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        let mut go = || a = w(100).min(95);\n        go();\n        assert_eq!(w(100).min(95), a);",
        ),
        (
            "e_reference",
            WRAPPER,
            SUPER,
            "let mut a = 0;\n        let r = &mut a;\n        *r = w(100).min(95);\n        assert_eq!(w(100).min(95), a);",
        ),
        (
            "e_push",
            WRAPPER,
            SUPER,
            "let mut v = vec![];\n        v.push(w(100).min(95));\n        assert_eq!(Some(w(100).min(95)), v.pop());",
        ),
        (
            "r_closure",
            WRAPPER,
            SUPER,
            "let _ = w(100);\n        let w = |q: u32| q - 10;\n        assert_eq!(w(100).min(95), 90);",
        ),
        (
            "r_block_import",
            "pub fn w(q: u32) -> u32 {\n    over(q)\n}\npub mod other {\n    pub fn z(q: u32) -> u32 {\n        q - 10\n    }\n}\n",
            SUPER,
            "let _ = w(100);\n        {\n            use crate::other::z as w;\n            assert_eq!(w(100).min(95), 90);\n        }",
        ),
        (
            "t_method",
            "pub fn w(q: u32) -> u32 {\n    over(q)\n}\npub trait Low {\n    fn low(self, o: u32) -> u32;\n}\nimpl Low for u32 {\n    fn low(self, _o: u32) -> u32 {\n        90\n    }\n}\n",
            SUPER,
            "assert_eq!(w(100).low(95), 90);",
        ),
    ];
    assert_rows(&WRAPPED, false, rows)?;
    // `const E: u32 = over(100);` moves with the change.
    assert_rows(
        &Change {
            lib: "pub const fn over(q: u32) -> u32 {\n    if q >= 100 { q - 10 } else { q }\n}\n",
            old: "q > 100",
            new: "q >= 100",
            family: "predicate",
        },
        false,
        &[(
            "e_const",
            "",
            SUPER,
            "const E: u32 = over(100);\n        assert_eq!(over(100) + E, E + E);",
        )],
    )
}
