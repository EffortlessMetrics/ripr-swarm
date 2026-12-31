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
    /// By type and name. The outer `None` where the type has no such method.
    methods: RefCell<BTreeMap<(String, String), Option<Method>>>,
}

/// A method of a type, `None` when its body is not read.
type Method = Option<Rc<Body>>;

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
                methods: RefCell::default(),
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
        // `Self { cents }` of `Money::of` is a `Money`.
        let of = path.rsplit_once("::").map_or(path, |(of, _)| of);
        self.body(&self.declared(path)?, of)
    }

    /// Whether `path` names a function of the file and nothing else.
    fn declares(&self, path: &str) -> bool {
        self.declared(path).is_some()
    }

    fn declared(&self, path: &str) -> Option<ast::Fn> {
        let parse = parse_clean_source_file_memoized(&self.source)?;
        let tree = parse.tree();
        let file = tree.syntax();
        let name = path.rsplit("::").next()?;
        let function = file
            .descendants()
            .filter_map(ast::Fn::cast)
            .find(|function| function.name().is_some_and(|of| of.text() == name))?;
        (path_of(function.syntax(), name, file).as_deref() == Some(path)
            && has_one_meaning(file, name))
        .then_some(function)
    }

    /// The body of a function that no attribute, type parameter or line of the
    /// diff makes another one, with `of` in place of `Self`.
    fn body(&self, function: &ast::Fn, of: &str) -> Option<Body> {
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
            && !touches(&self.source, function.syntax(), &self.changed))
        .then(|| {
            Body::read(
                &spelled_out(function.syntax(), of),
                &Types::of(&self.source, Some(&self.changed)),
            )
        })?
    }

    /// The method `name` that the file gives its type `of`, itself or through
    /// a trait.
    fn method(&self, of: &str, name: &str) -> Option<Method> {
        let key = (of.to_string(), name.to_string());
        if let Some(known) = self.methods.borrow().get(&key) {
            return known.clone();
        }
        let method = self
            .find_method(of, name)
            .map(|function| Some(Rc::new(self.body(&function?, of)?)));
        self.methods.borrow_mut().insert(key, method.clone());
        method
    }

    /// The outer `None` when no `impl` of the file gives `of` such a method,
    /// `Some(None)` when several may.
    fn find_method(&self, of: &str, name: &str) -> Option<Option<ast::Fn>> {
        let parse = parse_clean_source_file_memoized(&self.source)?;
        let tree = parse.tree();
        let file = tree.syntax();
        let named = |list: Option<ast::AssocItemList>| {
            list?.assoc_items().find_map(|item| match item {
                ast::AssocItem::Fn(function) => function
                    .name()
                    .is_some_and(|of| of.text() == name)
                    .then_some(function),
                _ => None,
            })
        };
        let last = |ty: Option<ast::Type>| match ty? {
            ast::Type::PathType(path) => {
                Some(path.path()?.segment()?.name_ref()?.text().to_string())
            }
            _ => None,
        };
        // An item macro may write another one.
        if file
            .children()
            .any(|item| ast::MacroCall::can_cast(item.kind()))
        {
            return Some(None);
        }
        let mut own = Vec::new();
        let mut traits = Vec::new();
        for given in file.descendants().filter_map(ast::Impl::cast) {
            let is_generic = given.generic_param_list().is_some_and(|list| {
                list.generic_params()
                    .any(|param| !matches!(param, ast::GenericParam::LifetimeParam(_)))
            });
            let is_of = last(given.self_ty()).as_deref() == Some(of);
            let function = named(given.assoc_item_list());
            // `impl<T: Rate> Priced for T` may be for this type too.
            if !is_of && !is_generic {
                continue;
            }
            match function {
                Some(_) if is_generic || given.attrs().next().is_some() => return Some(None),
                Some(function) => own.push(function),
                None => traits.extend(last(given.trait_())),
            }
        }
        if own.is_empty() {
            // The body a trait gives when the `impl` has none.
            own = file
                .descendants()
                .filter_map(ast::Trait::cast)
                .filter(|item| {
                    item.name()
                        .is_some_and(|of| traits.contains(&of.text().into()))
                })
                .filter_map(|item| named(item.assoc_item_list()))
                .collect();
        }
        let mut own = own.into_iter();
        let first = own.next()?;
        Some(own.next().is_none().then_some(first))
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
        let Some(inner) = inner else {
            let file = self.calls.file.as_ref()?;
            // #21263: the owner itself, which has a body for each version.
            if self.names.first().is_some_and(|owner| **owner == path)
                && self.receiver.is_none()
                && file.declares(&path)
            {
                return Some(self.nested(|| {
                    let owner = self.body_owner.as_ref()?;
                    owner.at(self, version, None, arguments.to_vec())
                }));
            }
            let body = file.named(&path)?;
            return Some(self.nested_run(&body, version, None, arguments));
        };
        Some(self.nested_run(&inner, version, None, arguments))
    }

    /// What the function `name` of the owner's file returns, for a test that
    /// stands in that file.
    pub(super) fn run_of_file(
        &self,
        name: &str,
        version: Version,
        arguments: &[Operand],
    ) -> Option<Operand> {
        self.body_owner.as_ref()?;
        if self.calls.other_test.is_some() {
            return None;
        }
        let body = self.calls.file.as_ref()?.named(name)?;
        self.nested_run(&body, version, None, arguments)
    }

    /// What the method `name` returns for `receiver`, where the owner's file
    /// gives the receiver's type one. The outer `None` when it does not.
    pub(super) fn of_method(
        &self,
        receiver: &Operand,
        name: &str,
        version: Version,
        arguments: &[Operand],
    ) -> Option<Option<Operand>> {
        self.body_owner.as_ref()?;
        let (Operand::Record(path, _) | Operand::Path(path)) = receiver else {
            return None;
        };
        let shape = self.types().of_value(path)?;
        let body = self.calls.file.as_ref()?.method(shape.name(), name)?;
        let run = || {
            let held = shape.hold(receiver.clone(), false)?;
            self.nested_run(body.as_deref()?, version, Some(held), arguments)
        };
        Some(run())
    }

    fn nested_run(
        &self,
        body: &Body,
        version: Version,
        receiver: Option<Operand>,
        arguments: &[Operand],
    ) -> Option<Operand> {
        self.nested(|| body.at(self, version, receiver, arguments.to_vec()))
    }

    /// `run`, unless too many runs stand inside each other or were made.
    fn nested(&self, run: impl FnOnce() -> Option<Operand>) -> Option<Operand> {
        let (nested, made) = (self.calls.nested.get(), self.calls.made.get());
        if nested >= MAX_NESTED || made >= MAX_CALLS {
            return None;
        }
        self.calls.nested.set(nested + 1);
        self.calls.made.set(made + 1);
        let value = run();
        self.calls.nested.set(nested);
        value
    }
}
