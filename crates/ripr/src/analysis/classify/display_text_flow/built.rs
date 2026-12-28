//! Whether a value that a test formats has the type `T` whose `Display` text
//! changed, when the test builds it or a function returns it (#5334).
//!
//! `T::Variant`, `T(..)`, `T { .. }` and a call of a function declared to
//! return `T` are read. Every name on the way is followed to its declaration by
//! [`super::names`]. What the value holds is not read, only the variant it spells.

use super::Variant;
use super::before::Before;
use super::names::{Builds, Declared, Namespace, Target, plain, segments, type_path};
use super::raised::{DISPLAY, asking_module, called_function, implementing_type, plain_type};
use crate::analysis::facts::TestSummary;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::ast::{HasAttrs, HasName};
use ra_ap_syntax::{AstNode, ast};
use std::path::Path;

/// The value a test formats, without its `&`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Built {
    path: Vec<String>,
    form: Form,
    /// The type of the binding that holds the value, when the test spells one.
    annotation: Option<Vec<String>>,
    /// The value is still the one built when it is formatted.
    settled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Form {
    /// `T` or `T::Variant`.
    Path,
    /// `T(..)`, `T::Variant(..)`, `make(..)` or `T::new(..)`.
    Call,
    /// `T { .. }` or `T::Variant { .. }`.
    Record,
}

/// A value of the changed type.
#[derive(Clone)]
pub(super) struct Formatted {
    /// The variant it is, when the test spells one.
    pub(super) variant: Option<Variant>,
}

impl Built {
    /// `annotation` is the declared type of the binding that `expr` initializes.
    /// `settled`: nothing can have replaced the value since `expr` built it.
    pub(super) fn read(
        expr: &ast::Expr,
        annotation: Option<&ast::Type>,
        settled: bool,
    ) -> Option<Self> {
        let (path, form) = match expr {
            ast::Expr::ParenExpr(inner) => return Self::read(&inner.expr()?, annotation, settled),
            // `*shape = ..` may replace the value behind a `&mut`.
            ast::Expr::RefExpr(inner) => {
                return Self::read(
                    &inner.expr()?,
                    annotation,
                    settled && inner.mut_token().is_none(),
                );
            }
            ast::Expr::PathExpr(value) => (value.path()?, Form::Path),
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                (callee.path()?, Form::Call)
            }
            ast::Expr::RecordExpr(record) => (record.path()?, Form::Record),
            _ => return None,
        };
        Some(Self {
            path: segments(&path)?,
            form,
            annotation: match annotation {
                Some(ty) => Some(type_path(ty)?),
                None => None,
            },
            settled,
        })
    }

    pub(super) fn spelled(&self) -> String {
        self.path.join("::")
    }

    /// The value, when it is of the self type of the `impl` `display` of `file`.
    pub(super) fn formats<'a>(
        &self,
        test: &TestSummary,
        display: &ast::Impl,
        file: &Path,
        index: &'a RustIndex,
        builds: &mut Builds<'a>,
        before: &mut Before<'a>,
    ) -> Option<Formatted> {
        let names = builds.of_test(index, &test.file)?;
        names.restart();
        // A type with parameters may have another `Display` for other arguments.
        let changed = plain_type(implementing_type(display, file, DISPLAY, &names)?)?;
        let here = asking_module(test, self.path.first()?, &names)?;
        let is_changed = |declared: &Declared| *declared == changed;
        let mut agrees = |path: &[String]| before.agrees_on_path(path, test, &names, index);
        // Any other declared type may convert the value, as `&str` does by `Deref`.
        if let Some(annotation) = &self.annotation {
            let here = asking_module(test, annotation.first()?, &names)?;
            if !is_changed(&names.type_named(&here, annotation)?) || !agrees(annotation) {
                return None;
            }
        }

        // `T { .. }`, `T(..)` and a unit `T`.
        let own = match self.form {
            Form::Record => names.type_named(&here, &self.path),
            Form::Path | Form::Call => match names.path(&here, &self.path, Namespace::Function) {
                Some(Target::Item(declared)) if matches!(declared.item, ast::Item::Struct(_)) => {
                    Some(declared)
                }
                _ => None,
            },
        };
        if let Some(own) = own {
            return (is_changed(&own) && agrees(&self.path)).then_some(Formatted { variant: None });
        }
        // A variant wins over an associated item of its name.
        if let Some((name, qualifier)) = self.path.split_last()
            && let Some(owner) = names.type_named(&here, qualifier)
            && let Some(variant) = variant(&owner, name)
        {
            return (is_changed(&owner) && agrees(qualifier)).then(|| Formatted {
                variant: self.settled.then_some(variant),
            });
        }
        let returned = (self.form == Form::Call)
            .then(|| called_function(&self.path, &here, &names, index)?.returned(&names))??;
        (is_changed(&returned)
            && before.call_returns_same_type(
                &self.path,
                test,
                &names,
                index,
                &changed,
            ))
        .then_some(Formatted { variant: None })
    }
}

fn variant(owner: &Declared, name: &str) -> Option<Variant> {
    let ast::Item::Enum(item) = &owner.item else {
        return None;
    };
    // Another item may answer for a variant that this build leaves out.
    let declared: Vec<String> = item
        .variant_list()?
        .variants()
        .filter(|variant| {
            !variant
                .attrs()
                .any(|attr| attr.syntax().text().to_string().contains("cfg"))
        })
        .map(|variant| Some(plain(variant.name()?.text())))
        .collect::<Option<_>>()?;
    declared.iter().any(|own| own == name).then(|| Variant {
        name: name.to_string(),
        declared,
    })
}
