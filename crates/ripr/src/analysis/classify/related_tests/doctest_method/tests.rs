#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
//! #17427: a doc example credits an inherent method only through a receiver
//! of the method's own type, imported from the library itself.

use super::doctest_calls_inherent_owner;
use crate::analysis::facts::{FunctionContainer, build_index};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An exclusively owned fixture directory, as `facts::doctests` tests make
/// (#17292).
fn temp_dir(name: &str) -> Result<TempDir, Box<dyn Error>> {
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent)?;
    let root = tempfile::Builder::new()
        .prefix(&format!("ripr-{name}-"))
        .tempdir_in(&parent)?
        .keep();
    Ok(TempDir(root))
}

fn package(root: &Path, lib: &str) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"method_doctest\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(root.join("src/lib.rs"), lib)?;
    Ok(())
}

/// Whether the doc example registered at `fence_line` relates to the
/// inherent `Meters::doubled`. Asserts the fixture parsed as intended first:
/// the owner is an inherent method and the example is a registered doctest.
fn admits(name: &str, lib: &str, fence_line: usize) -> Result<bool, Box<dyn Error>> {
    let dir = temp_dir(name)?;
    package(&dir.0, lib)?;
    let index = build_index(&dir.0, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| {
            function.name == "doubled"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "Meters"
                )
        })
        .cloned()
        .ok_or("inherent Meters::doubled not indexed")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.start_line == fence_line && index.doctest_source(test).is_some())
        .cloned()
        .ok_or("doc example not registered")?;
    Ok(doctest_calls_inherent_owner(&index, &owner, &test))
}

const OWN_EXAMPLE: &str = "pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// use method_doctest::Meters;
    /// let m = Meters(2);
    /// assert_eq!(m.doubled(), 4);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";

#[test]
fn the_methods_own_example_on_a_value_of_its_type_relates() -> Result<(), Box<dyn Error>> {
    assert!(admits("doctest-method-own", OWN_EXAMPLE, 4)?);
    let typed = OWN_EXAMPLE.replace("let m = Meters(2);", "let m: Meters = Meters(2);");
    assert!(admits("doctest-method-typed", &typed, 4)?);
    Ok(())
}

#[test]
fn a_sibling_methods_example_that_calls_the_method_relates() -> Result<(), Box<dyn Error>> {
    let lib = "pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// use method_doctest::Meters;
    /// let m = Meters(2);
    /// assert_eq!(m.doubled(), 4);
    /// ```
    pub fn quadrupled(&self) -> u32 {
        self.doubled() * 2
    }

    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";
    assert!(admits("doctest-method-sibling", lib, 4)?);
    Ok(())
}

#[test]
fn an_example_that_never_calls_the_method_does_not_relate() -> Result<(), Box<dyn Error>> {
    // A comment or doc prose naming the method is no call.
    let commented = "pub struct Meters(pub u32);

impl Meters {
    /// Like `m.doubled()`.
    ///
    /// ```
    /// use method_doctest::Meters;
    /// let m = Meters(2);
    /// // assert_eq!(m.doubled(), 4);
    /// assert_eq!(m.0, 2);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";
    assert!(!admits("doctest-method-comment", commented, 6)?);
    let other = "pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// use method_doctest::Meters;
    /// let m = Meters(2);
    /// assert_eq!(m.tripled(), 6);
    /// ```
    pub fn tripled(&self) -> u32 {
        self.0 * 3
    }

    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";
    assert!(!admits("doctest-method-other", other, 4)?);
    Ok(())
}

#[test]
fn a_receiver_of_another_type_does_not_relate() -> Result<(), Box<dyn Error>> {
    let extension = "pub trait Doubler { fn doubled(&self) -> u32; }
impl Doubler for Vec<u32> { fn doubled(&self) -> u32 { 4 } }

pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// use method_doctest::Doubler;
    /// let v = vec![1u32];
    /// assert_eq!(v.doubled(), 4);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";
    assert!(!admits("doctest-method-extension", extension, 7)?);
    let twin = "pub struct Meters(pub u32);
pub struct Feet(pub u32);

impl Feet {
    pub fn doubled(&self) -> u32 {
        self.0 + self.0
    }
}

impl Meters {
    /// ```
    /// use method_doctest::Feet;
    /// let m = Feet(2);
    /// assert_eq!(m.doubled(), 4);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 2
    }
}
";
    assert!(!admits("doctest-method-twin", twin, 11)?);
    Ok(())
}

#[test]
fn a_type_name_the_example_binds_elsewhere_does_not_relate() -> Result<(), Box<dyn Error>> {
    let local = OWN_EXAMPLE.replace(
        "/// use method_doctest::Meters;",
        "/// struct Meters(u32);\n    /// impl Meters { fn doubled(&self) -> u32 { 4 } }",
    );
    assert!(!admits("doctest-method-local", &local, 4)?);
    let renamed = OWN_EXAMPLE
        .replace(
            "use method_doctest::Meters;",
            "use method_doctest::Meters as M;",
        )
        .replace("let m = Meters(2);", "let m = M(2);");
    assert!(!admits("doctest-method-renamed", &renamed, 4)?);
    // rustdoc adds no `use`: without an import the example cannot name the
    // library's type, so the bare name is not established.
    let unimported = OWN_EXAMPLE.replace("    /// use method_doctest::Meters;\n", "");
    assert!(!admits("doctest-method-unimported", &unimported, 4)?);
    let foreign_glob = OWN_EXAMPLE.replace(
        "use method_doctest::Meters;",
        "use method_doctest::Meters;\n    /// use std::collections::*;",
    );
    assert!(!admits("doctest-method-foreign-glob", &foreign_glob, 4)?);
    Ok(())
}

#[test]
fn a_non_running_fence_registers_no_example_to_relate() -> Result<(), Box<dyn Error>> {
    for fence in ["ignore", "no_run", "compile_fail", "should_panic"] {
        let lib = OWN_EXAMPLE.replacen("/// ```\n", &format!("/// ```{fence}\n"), 1);
        let dir = temp_dir("doctest-method-fence")?;
        package(&dir.0, &lib)?;
        let index = build_index(&dir.0, &[PathBuf::from("src/lib.rs")])?;
        assert!(
            index
                .tests()
                .iter()
                .all(|test| index.doctest_source(test).is_none()),
            "{fence}"
        );
    }
    Ok(())
}
