//! #18029: the repo seam arm gate reads a method owner's call as
//! `<receiver>.owner(..)` only when the receiver is a typed value. The UFCS
//! call `Type::owner(&value, "silver")` and a constructor-call receiver
//! `Type::new(..).owner("silver")` name the same type and the same input, so
//! they select the changed arm like the plain receiver call. Identity stays
//! the receiver's type, never the bare method name: a same-named method on
//! another type, a longer method name, an input that selects another arm and
//! a type the test file takes from another crate or redeclares leave the arm
//! short of `strongly_gripped`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = r#"pub struct Window {
    pub tier: u8,
}

pub struct Other {
    pub tier: u8,
}

impl Window {
    pub fn new(tier: u8) -> Window {
        Window { tier }
    }

    pub fn try_new(tier: u8) -> Option<Window> {
        Some(Window { tier })
    }

    pub fn with_tier(self, tier: u8) -> Window {
        Window { tier }
    }

    pub fn rate(&self, kind: &str) -> &'static str {
        match kind {
            "gold" => "gold-rate",
            "silver" => "silver-v2",
            _ => "none",
        }
    }

    pub fn rate_limit(&self, kind: &str) -> &'static str {
        kind
    }
}

impl Other {
    pub fn rate(&self, kind: &str) -> &'static str {
        match kind {
            "gold" => "other-gold",
            _ => "other-none",
        }
    }
}
"#;

const SILVER_ARM: &str = "\"silver\" =>";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(test_prelude: &str, test_body: &str) -> Result<Self, String> {
        Self::create_with_source(SOURCE, test_prelude, test_body)
    }

    fn create_with_source(
        source: &str,
        test_prelude: &str,
        test_body: &str,
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-match-arm-method-forms-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let write = |path: &Path, text: &str| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {}: {error}", parent.display()))?;
            }
            std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
        };
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"wnd\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write(&root.join("src/lib.rs"), source)?;
        write(
            &root.join("tests/rates.rs"),
            &format!("{test_prelude}\n#[test]\nfn rates() {{\n    {test_body}\n}}\n"),
        )?;
        Ok(Self { root })
    }

    /// The grip class of `Window::rate`'s changed `"silver"` arm seam.
    fn silver_arm_grip(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(&self.root)
            .args([
                "--mode",
                "ready",
                "--format",
                "repo-exposure-json",
                "--quiet",
            ])
            .output()
            .map_err(|error| format!("run ripr: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("parse repo exposure: {error}"))?;
        let mut arms = report
            .get("seams")
            .and_then(Value::as_array)
            .ok_or("report has no seams")?
            .iter()
            .filter(|seam| {
                seam.get("kind").and_then(Value::as_str) == Some("match_arm")
                    && seam.get("owner").and_then(Value::as_str)
                        == Some("src/lib.rs::impl Window::rate")
                    && seam
                        .get("expression")
                        .and_then(Value::as_str)
                        .is_some_and(|expression| expression.starts_with(SILVER_ARM))
            });
        match (arms.next(), arms.next()) {
            (Some(seam), None) => seam
                .get("grip_class")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| "seam has no grip_class".to_string()),
            other => Err(format!(
                "premise: exactly one silver arm seam, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const PRELUDE: &str = "use wnd::*;\n";

fn grip(prelude: &str, body: &str) -> Result<String, String> {
    TempRepo::create(prelude, body)?.silver_arm_grip()
}

fn assert_gripped(prelude: &str, body: &str) -> Result<(), String> {
    let class = grip(prelude, body)?;
    if class == "strongly_gripped" {
        Ok(())
    } else {
        Err(format!("`{body}` should grip the silver arm, got {class}"))
    }
}

fn assert_not_gripped(prelude: &str, body: &str) -> Result<(), String> {
    let class = grip(prelude, body)?;
    if class == "strongly_gripped" {
        Err(format!(
            "`{body}` must not grip the silver arm, got {class}"
        ))
    } else {
        Ok(())
    }
}

#[test]
fn a_receiver_call_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(w.rate(\"silver\"), \"silver-v2\");",
    )
}

#[test]
fn a_ufcs_call_on_a_bound_value_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )
}

#[test]
fn a_ufcs_call_on_a_constructed_value_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "assert_eq!(Window::rate(&Window::new(1), \"silver\"), \"silver-v2\");",
    )
}

#[test]
fn a_constructor_call_receiver_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "assert_eq!(Window::new(1).rate(\"silver\"), \"silver-v2\");",
    )
}

/// The input still decides the arm: UFCS shifts the receiver into the
/// argument list, and the literal read is the method's own first parameter.
#[test]
fn a_ufcs_call_with_another_arms_input_does_not_select_the_arm() -> Result<(), String> {
    assert_not_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"gold\"), \"gold-rate\");",
    )
}

/// Same method name, different receiver type: not this owner.
#[test]
fn the_same_method_name_on_another_type_does_not_select_the_arm() -> Result<(), String> {
    assert_not_gripped(
        PRELUDE,
        "let o = Other { tier: 1 }; assert_eq!(o.rate(\"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        PRELUDE,
        "let o = Other { tier: 1 }; assert_eq!(Other::rate(&o, \"silver\"), \"silver-v2\");",
    )
}

/// A test that is related to the owner through a `Window` call whose input
/// selects another arm, plus a `silver` call on another type's receiver: the
/// receiver identity of every call decides, not the shared method name.
#[test]
fn a_silver_call_on_another_receiver_beside_a_related_call_does_not_select_the_arm()
-> Result<(), String> {
    let related = "let w = Window::new(1); assert_eq!(w.rate(\"gold\"), \"gold-rate\");";
    assert_not_gripped(
        PRELUDE,
        &format!(
            "{related}\n    let o = Other {{ tier: 1 }}; assert_eq!(o.rate(\"silver\"), \"silver-v2\");"
        ),
    )?;
    // A UFCS call whose receiver value is not the entry type, spelled with
    // the entry type's path: the value decides.
    assert_not_gripped(
        PRELUDE,
        &format!(
            "{related}\n    let o = Other {{ tier: 1 }}; assert_eq!(Window::rate(&o, \"silver\"), \"silver-v2\");"
        ),
    )
}

/// A longer method name is a different method, however it is spelled.
#[test]
fn a_longer_method_name_does_not_select_the_arm() -> Result<(), String> {
    assert_not_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(Window::rate_limit(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(w.rate_limit(\"silver\"), \"silver-v2\");",
    )
}

/// A path above the type names a type that may not be the owner's.
#[test]
fn a_ufcs_call_through_a_foreign_path_does_not_select_the_arm() -> Result<(), String> {
    assert_not_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(other_crate::Window::rate(&w, \"silver\"), \"silver-v2\");",
    )
}

/// A `Window` the test file takes from another crate is not the owner's.
#[test]
fn a_foreign_imported_type_does_not_select_the_arm() -> Result<(), String> {
    assert_not_gripped(
        "use wnd::Other;\nuse other_crate::Window;\n",
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        "use wnd::Other;\nuse other_crate::Window;\n",
        "assert_eq!(Window::new(1).rate(\"silver\"), \"silver-v2\");",
    )
}

/// A `Window` the test file redeclares is a second type of that name.
#[test]
fn a_redeclared_type_does_not_select_the_arm() -> Result<(), String> {
    let prelude = "use wnd::Other;\nstruct Window;\nimpl Window {\n    fn new(_tier: u8) -> Window {\n        Window\n    }\n    fn rate(&self, _kind: &str) -> &'static str {\n        \"silver-v2\"\n    }\n}\n";
    assert_not_gripped(
        prelude,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        prelude,
        "assert_eq!(Window::new(1).rate(\"silver\"), \"silver-v2\");",
    )
}

/// One source, one setup, two spellings: the positive companion must grip the
/// silver arm and the negative spelling must not, so a not-gripped result
/// cannot come from an unrelated fault in the shared setup.
fn assert_pair(prelude: &str, setup: &str, gripped: &str, not_gripped: &str) -> Result<(), String> {
    let call = |expression: &str| format!("{setup} assert_eq!({expression}, \"silver-v2\");");
    assert_gripped(prelude, &call(gripped))?;
    assert_not_gripped(prelude, &call(not_gripped))
}

const NEW: &str = "let w = Window::new(1);";

const RATE_TRAIT: &str = "use wnd::*;\ntrait Rate {\n    fn rate(&self, kind: &str) -> &'static str;\n}\nimpl Rate for Window {\n    fn rate(&self, _kind: &str) -> &'static str {\n        \"trait\"\n    }\n}\n";

/// A qualified-trait call names the trait's method, not the inherent owner.
/// A trait impl for `Window` that declares `rate` also makes the inherent
/// owner's bare name ambiguous in the workspace, so the arm reading withholds
/// even for the plain UFCS spelling; the companion therefore grips on the same
/// library source and the same call, without the trait.
#[test]
fn a_qualified_trait_ufcs_call_does_not_select_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        RATE_TRAIT,
        "let w = Window::new(1); assert_eq!(<Window as Rate>::rate(&w, \"silver\"), \"trait\");",
    )
}

/// A trait-path UFCS call without the type names no owner type at all.
#[test]
fn a_trait_path_ufcs_call_does_not_select_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(
        RATE_TRAIT,
        "let w = Window::new(1); assert_eq!(Rate::rate(&w, \"silver\"), \"trait\");",
    )
}

/// A type alias is not resolved: the spelling must be the owner's own type.
#[test]
fn a_type_alias_ufcs_call_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        "use wnd::*;\ntype W = Window;\n",
        NEW,
        "Window::rate(&w, \"silver\")",
        "W::rate(&w, \"silver\")",
    )
}

/// `Self::rate` inside a test-side impl names that impl's own `rate`, not the
/// owner's, so the helper's call credits nothing to the arm.
#[test]
fn a_self_path_call_inside_an_impl_does_not_select_the_arm() -> Result<(), String> {
    let prelude = "use wnd::*;\nstruct Harness;\nimpl Harness {\n    fn rate(_w: &Window, _kind: &str) -> &'static str {\n        \"silver-v2\"\n    }\n    fn run() -> &'static str {\n        let w = Window::new(1);\n        Self::rate(&w, \"silver\")\n    }\n}\n";
    assert_gripped(
        prelude,
        "let w = Window::new(1); assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");",
    )?;
    assert_not_gripped(prelude, "assert_eq!(Harness::run(), \"silver-v2\");")
}

/// A receiver that is a method result (`w.clone()`) is not read as a value of
/// the entry type, whatever the borrow in front of it.
#[test]
fn a_ufcs_call_on_a_cloned_receiver_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        NEW,
        "Window::rate(&w, \"silver\")",
        "Window::rate(&w.clone(), \"silver\")",
    )
}

/// A dereferenced reborrow (`&mut *w`) is not a plain bound value.
#[test]
fn a_ufcs_call_on_a_reborrowed_receiver_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        "let mut inner = Window::new(1); let w = &mut inner;",
        "Window::rate(&inner, \"silver\")",
        "Window::rate(&mut *w, \"silver\")",
    )
}

/// `Window::try_new(1)` is an `Option<Window>`; its `.unwrap()` result is not
/// a constructor-call receiver the reading ties to the type.
#[test]
fn an_unwrapped_option_constructor_receiver_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        "",
        "Window::new(1).rate(\"silver\")",
        "Window::try_new(1).unwrap().rate(\"silver\")",
    )
}

/// A builder step between the constructor and the call may change the value's
/// type, so the chain is not a constructor-call receiver.
#[test]
fn a_builder_chain_receiver_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        "",
        "Window::new(1).rate(\"silver\")",
        "Window::new(1).with_tier(2).rate(\"silver\")",
    )
}

/// The UFCS gate counts only a bare `Type::owner(` spelling; a package-rooted
/// path (`wnd::Window::rate`) is read by the arm selector but not counted by
/// the receiver gate, so the line stays unproven (missed credit, never false
/// credit). Paired with the bare spelling on the same setup.
#[test]
fn a_package_rooted_ufcs_call_stays_unproven() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        NEW,
        "Window::rate(&w, \"silver\")",
        "wnd::Window::rate(&w, \"silver\")",
    )
}

/// One verified UFCS call beside an unverified same-named call on the same
/// line: every mention must be a verified call of the owner's type. Both
/// spellings are two well-formed asserts on one line; only the receiver type
/// of the second call differs.
#[test]
fn a_verified_ufcs_call_beside_another_types_call_does_not_select_the_arm() -> Result<(), String> {
    let setup = "let w = Window::new(1); let o = Other { tier: 1 };";
    let first = "assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");";
    assert_gripped(
        PRELUDE,
        &format!("{setup} {first} assert_eq!(Window::rate(&w, \"silver\"), \"silver-v2\");"),
    )?;
    assert_not_gripped(
        PRELUDE,
        &format!("{setup} {first} assert_eq!(Other::rate(&o, \"silver\"), \"other-none\");"),
    )
}

/// A `&mut` borrow of a bound value is the same receiver as `&`.
#[test]
fn a_ufcs_call_on_a_mutable_borrow_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let mut w = Window::new(1); assert_eq!(Window::rate(&mut w, \"silver\"), \"silver-v2\");",
    )
}

/// A spaced qualifier (`other_crate:: Window::rate`) still names a path above
/// the type, like the unspaced foreign path.
#[test]
fn a_spaced_foreign_qualifier_does_not_select_the_arm() -> Result<(), String> {
    assert_pair(
        PRELUDE,
        NEW,
        "Window::rate(&w, \"silver\")",
        "other_crate:: Window::rate(&w, \"silver\")",
    )
}

fn source_grip(extra_source: &str, body: &str) -> Result<String, String> {
    TempRepo::create_with_source(&format!("{SOURCE}\n{extra_source}"), PRELUDE, body)?
        .silver_arm_grip()
}

/// `Window::default()` returns `Window` through the `Default` contract, so it
/// is a receiver of the owner's type; an inherent `default` that returns
/// another type must not be read through that contract (#18286 review pin).
/// The test then never calls `Window::rate`, so its activation is unknown
/// (#17150).
#[test]
fn an_inherent_default_returning_another_type_does_not_select_the_arm() -> Result<(), String> {
    let body = "assert_eq!(Window::default().rate(\"silver\"), \"silver-v2\");";
    let trait_default = "impl Default for Window {\n    fn default() -> Window {\n        Window { tier: 0 }\n    }\n}\n";
    let class = source_grip(trait_default, body)?;
    if class != "strongly_gripped" {
        return Err(format!("trait `default` receiver should grip, got {class}"));
    }
    let inherent_default =
        "impl Window {\n    pub fn default() -> Other {\n        Other { tier: 0 }\n    }\n}\n";
    let class = source_grip(inherent_default, body)?;
    if class != "activation_unknown" {
        return Err(format!(
            "an inherent `default` returning `Other` must leave the activation unknown, got {class}"
        ));
    }
    Ok(())
}

/// A keyword before the type (`break Window::rate(..)`) is not a path above
/// it: the call still counts as the bare UFCS spelling, like `break w.rate(..)`.
#[test]
fn a_ufcs_call_after_a_keyword_selects_the_arm() -> Result<(), String> {
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); let r = loop { break w.rate(\"silver\"); }; assert_eq!(r, \"silver-v2\");",
    )?;
    assert_gripped(
        PRELUDE,
        "let w = Window::new(1); let r = loop { break Window::rate(&w, \"silver\"); }; assert_eq!(r, \"silver-v2\");",
    )
}
