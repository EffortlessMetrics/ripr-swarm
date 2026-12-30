//! #21318: the other functions of the owner's file that its two versions call.
//!
//! `h(n)` replaced by `n * 3` gives the old value at a tested input only when
//! `h` is run there. A function is run when the file declares its name once, at
//! the top, in a module of the file or in an `impl` of one of its types, when
//! the diff leaves its lines alone, and when its body is one the evaluation
//! reads. Any other call leaves the version unread, as before.

use super::body_owner::Body;
use super::constants::{has_one_meaning, path_of, touches};
use super::receiver::spelled_out;
use super::types::Types;
use super::{
    BTreeMap, Operand, Reading, Version, count_name_tokens, parse_clean_source_file_memoized,
};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasAttrs, HasGenericParams, HasName},
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How many of these calls stand inside each other.
const MAX_NESTED: usize = 8;
/// How many one reading makes, whatever calls what.
const MAX_CALLS: usize = 20_000;

/// The functions of one file, each read when a version first calls it.
pub(super) struct FileFunctions {
    source: String,
    changed: Vec<usize>,
    read: RefCell<BTreeMap<String, Option<Rc<Body>>>>,
}

thread_local! {
    /// The file last asked about. Each test of an owner asks about one file.
    static LAST: RefCell<Option<Rc<FileFunctions>>> = const { RefCell::new(None) };
}

impl FileFunctions {
    /// The functions of `source`, whose lines `changed` the diff touches.
    pub(super) fn of(source: &str, changed: &[usize]) -> Rc<Self> {
        LAST.with(|last| {
            if let Some(known) = &*last.borrow()
                && known.changed == changed
                && known.source == source
            {
                return Rc::clone(known);
            }
            let functions = Rc::new(Self {
                source: source.to_string(),
                changed: changed.to_vec(),
                read: RefCell::default(),
            });
            *last.borrow_mut() = Some(Rc::clone(&functions));
            functions
        })
    }

    fn named(&self, path: &str) -> Option<Rc<Body>> {
        if let Some(known) = self.read.borrow().get(path) {
            return known.clone();
        }
        let body = self.find(path).map(Rc::new);
        self.read
            .borrow_mut()
            .insert(path.to_string(), body.clone());
        body
    }

    fn find(&self, path: &str) -> Option<Body> {
        let parse = parse_clean_source_file_memoized(&self.source)?;
        let tree = parse.tree();
        let file = tree.syntax();
        let name = path.rsplit("::").next()?;
        let function = file
            .descendants()
            .filter_map(ast::Fn::cast)
            .find(|function| function.name().is_some_and(|of| of.text() == name))?;
        // One of these leaves what a call returns alone.
        let plain = function.attrs().all(|attribute| {
            attribute.simple_name().is_some_and(|name| {
                matches!(
                    name.as_str(),
                    "inline" | "must_use" | "allow" | "expect" | "doc" | "cold"
                )
            })
        });
        (plain
            && function.generic_param_list().is_none()
            && path_of(function.syntax(), name, file).as_deref() == Some(path)
            && has_one_meaning(file, name)
            && !touches(&self.source, function.syntax(), &self.changed))
        .then(|| {
            // `Self { cents }` of `Money::of` is a `Money`.
            let of = path.rsplit_once("::").map_or(path, |(of, _)| of);
            Body::read(
                &spelled_out(function.syntax(), of),
                &Types::of(&self.source, Some(&self.changed)),
            )
        })?
    }
}

/// The functions a reading may run, and how many it has run.
pub(super) struct Calls {
    /// The owner's file.
    file: Option<Rc<FileFunctions>>,
    /// The test's body when it is in another file, where a name in one of its
    /// closures may be another function's.
    other_test: Option<String>,
    /// The functions declared in the body that is running.
    inner: RefCell<BTreeMap<String, Rc<Body>>>,
    /// How many bodies of the owner's file are running inside each other.
    running: Cell<usize>,
    nested: Cell<usize>,
    made: Cell<usize>,
}

impl Calls {
    pub(super) fn of(file: Option<Rc<FileFunctions>>, other_test: Option<String>) -> Self {
        Self {
            file,
            other_test,
            inner: RefCell::default(),
            running: Cell::new(0),
            nested: Cell::new(0),
            made: Cell::new(0),
        }
    }

    /// Have the functions a body declares at hand, and give back those of the
    /// body that called it.
    pub(super) fn enter(&self, inner: &BTreeMap<String, Rc<Body>>) -> BTreeMap<String, Rc<Body>> {
        self.running.set(self.running.get() + 1);
        self.inner.replace(inner.clone())
    }

    pub(super) fn leave(&self, outer: BTreeMap<String, Rc<Body>>) {
        self.running.set(self.running.get().saturating_sub(1));
        self.inner.replace(outer);
    }
}

impl Reading<'_> {
    /// What the function that `callee` names returns, where the owner's file
    /// declares one. The outer `None` when it is no such call.
    pub(super) fn of_file(
        &self,
        callee: &ast::Expr,
        names: &BTreeMap<String, Operand>,
        version: Version,
        arguments: &[Operand],
    ) -> Option<Option<Operand>> {
        self.body_owner.as_ref()?;
        let ast::Expr::PathExpr(callee) = callee else {
            return None;
        };
        let path = callee.syntax().text().to_string();
        let inner = self.calls.inner.borrow().get(&path).cloned();
        if names.contains_key(&path)
            || inner.is_none()
                // A body of the owner's file names that file's functions.
                && self.calls.running.get() == 0
                && self.calls.other_test.as_ref().is_some_and(|test| {
                    path.rsplit("::")
                        .next()
                        .is_none_or(|of| count_name_tokens(test, of) > 0)
                })
        {
            return None;
        }
        let body = match inner {
            Some(inner) => inner,
            None => self.calls.file.as_ref()?.named(&path)?,
        };
        let (nested, made) = (self.calls.nested.get(), self.calls.made.get());
        if nested >= MAX_NESTED || made >= MAX_CALLS {
            return Some(None);
        }
        self.calls.nested.set(nested + 1);
        self.calls.made.set(made + 1);
        let value = body.at(self, version, None, arguments.to_vec());
        self.calls.nested.set(nested);
        Some(value)
    }
}
