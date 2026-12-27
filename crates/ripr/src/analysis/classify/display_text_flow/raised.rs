//! Whether the call a test takes an `Err` value from returns `Result<_, T>`
//! for the error type `T` whose `Display` text changed (#5334).
//!
//! Three calls are read: a free function, an inherent `Type::name(..)`, and
//! `"..".parse::<Type>()`. Every name on the way (the function, its type, the
//! `Result` and the error in its signature) is followed to its declaration by
//! [`Names`].

use super::names::{
    Builds, Declared, Lookup, MAX_STEPS, Module, Names, Namespace, Target, block_may_bind,
    item_list, plain, segments, type_path, visible_from,
};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, TestSummary};
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::ast::{HasArgList, HasGenericParams, HasName};
use ra_ap_syntax::{AstNode, ast};
use std::path::Path;
use std::rc::Rc;

/// `std::fmt::Display`, below the crate.
pub(super) const DISPLAY: &[&str] = &["fmt", "Display"];

/// Aliases of `Result` followed for one signature.
const MAX_ALIASES: usize = 4;

/// The call whose `Err` value the test formats.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Raised {
    /// `name(..)`, `path::name(..)` or `Type::name(..)`.
    Call(Vec<String>),
    /// `"..".parse::<Type>()`.
    Parse(Vec<String>),
}

/// The names a signature takes from generic parameters.
struct Generics(Vec<String>);

impl Raised {
    pub(super) fn read(expr: &ast::Expr) -> Option<Self> {
        match expr {
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                segments(&callee.path()?).map(Self::Call)
            }
            // A `&str` has an inherent `parse`, which no trait can replace.
            ast::Expr::MethodCallExpr(call) => {
                let ast::Expr::Literal(text) = call.receiver()? else {
                    return None;
                };
                if call.name_ref()?.text() != "parse"
                    || call.arg_list()?.args().next().is_some()
                    || !matches!(text.kind(), ast::LiteralKind::String(_))
                {
                    return None;
                }
                let mut arguments = call
                    .syntax()
                    .children()
                    .find_map(ast::GenericArgList::cast)?
                    .generic_args();
                let (Some(ast::GenericArg::TypeArg(target)), None) =
                    (arguments.next(), arguments.next())
                else {
                    return None;
                };
                type_path(&target.ty()?).map(Self::Parse)
            }
            _ => None,
        }
    }

    /// The call as the evidence names it.
    pub(super) fn spelled(&self) -> String {
        match self {
            Self::Call(path) => path.join("::"),
            Self::Parse(path) => format!("{}::from_str", path.join("::")),
        }
    }

    /// The name and the qualifier of a called path.
    pub(super) fn call(&self) -> Option<(&str, Option<String>)> {
        let Self::Call(path) = self else {
            return None;
        };
        let (name, qualifier) = path.split_last()?;
        Some((name, (!qualifier.is_empty()).then(|| qualifier.join("::"))))
    }

    /// Whether this call in `test` runs a function that returns
    /// `Result<_, T>`, where `T` is the self type of the `impl` `display` of
    /// `file`.
    pub(super) fn returns<'a>(
        &self,
        test: &TestSummary,
        display: &ast::Impl,
        file: &Path,
        index: &'a RustIndex,
        builds: &mut Builds<'a>,
    ) -> bool {
        builds
            .of_test(index, &test.file)
            .and_then(|names| {
                names.restart();
                self.returns_error(test, display, file, index, &names)
            })
            .is_some()
    }

    fn returns_error(
        &self,
        test: &TestSummary,
        display: &ast::Impl,
        file: &Path,
        index: &RustIndex,
        names: &Names,
    ) -> Option<()> {
        let error = implementing_type(display, file, DISPLAY, names)?;
        let (Self::Call(path) | Self::Parse(path)) = self;
        let here = asking_module(test, path.first()?, index, names)?;

        let runs = match self {
            Self::Parse(path) => {
                let target = plain_type(names.type_named(&here, path)?)?;
                standard_from_str(&target, names, index)?
            }
            Self::Call(path) => called_function(path, &here, names, index)?,
        };
        (runs.error(names)? == error).then_some(())
    }
}

/// The type that `item`, an `impl` of `file`, implements the standard trait
/// `path` for, when all of the `impl` is built as written.
pub(super) fn implementing_type(
    item: &ast::Impl,
    file: &Path,
    path: &[&str],
    names: &Names,
) -> Option<Declared> {
    let home = names.module_of(file, &item_list(item.syntax())?)?;
    if !names.is_standard(item, &home, path) {
        return None;
    }
    // A gated function has a twin that may do what the test pins.
    let items = item.assoc_item_list()?;
    if !names.is_built_in(item, &home)
        || !items
            .assoc_items()
            .all(|item| names.is_built_in(&item, &home))
    {
        return None;
    }
    names.type_named(&home, &type_path(&item.self_ty()?)?)
}

/// The module whose names `test` reads. `None` when the test itself may bind
/// `name`, the first of the path it calls.
pub(super) fn asking_module(
    test: &TestSummary,
    name: &str,
    index: &RustIndex,
    names: &Names,
) -> Option<Rc<Module>> {
    let tree = index.source_syntax.get(index, &test.file)?;
    let mut functions = tree
        .tree()?
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.name().is_some_and(|name| {
                name.text() == test.name.as_str()
                    && (test.start_line..=test.end_line)
                        .contains(&tree.line(name.syntax().text_range().start()))
            })
        });
    let (Some(function), None) = (functions.next(), functions.next()) else {
        return None;
    };
    let here = names.module_of(&test.file, &item_list(function.syntax())?)?;
    (function.generic_param_list().is_none() && !block_may_bind(&function, name)).then_some(here)
}

/// The free or inherent function that the path of a call from `here` names.
pub(super) fn called_function(
    path: &[String],
    here: &Rc<Module>,
    names: &Names,
    index: &RustIndex,
) -> Option<Function> {
    match names.path(here, path, Namespace::Function) {
        Some(Target::Item(function)) => match &function.item {
            ast::Item::Fn(item) => Some(Function {
                item: item.clone(),
                module: Rc::clone(&function.module),
                container: None,
            }),
            _ => None,
        },
        _ => {
            let (name, qualifier) = path.split_last()?;
            let target = plain_type(names.type_named(here, qualifier)?)?;
            inherent_function(name, &target, here, names, index)
        }
    }
}

/// A type without parameters: every `impl` of it applies.
fn plain_type(declared: Declared) -> Option<Declared> {
    let generic = match &declared.item {
        ast::Item::Struct(item) => item.generic_param_list(),
        ast::Item::Enum(item) => item.generic_param_list(),
        ast::Item::Union(item) => item.generic_param_list(),
        _ => return None,
    };
    generic.is_none().then_some(declared)
}

/// The function a call runs, and where its signature is spelled.
pub(super) struct Function {
    item: ast::Fn,
    module: Rc<Module>,
    container: Option<(ast::Impl, Declared)>,
}

/// The function of the built `impl` that `summary` is in, when that `impl` is
/// of `target`.
fn function_of(
    summary: &FunctionSummary,
    target: &Declared,
    names: &Names,
    index: &RustIndex,
) -> Option<Function> {
    let item = index
        .source_syntax
        .get(index, &summary.file)?
        .declaration(summary)?;
    let container = item.syntax().ancestors().nth(2).and_then(ast::Impl::cast)?;
    let module = names.module_of(&summary.file, &item_list(container.syntax())?)?;
    if container.generic_param_list().is_some()
        || container.where_clause().is_some()
        || !names.is_built_in(&container, &module)
        || !names.is_built_in(&item, &module)
        || names.type_named(&module, &type_path(&container.self_ty()?)?)? != *target
    {
        return None;
    }
    Some(Function {
        item,
        module,
        container: Some((container, target.clone())),
    })
}

/// The inherent `target::name` that `from` may call. It wins over a trait's
/// function, and a second one in the build does not compile.
fn inherent_function(
    name: &str,
    target: &Declared,
    from: &Module,
    names: &Names,
    index: &RustIndex,
) -> Option<Function> {
    // A variant wins over a function of its name.
    if let ast::Item::Enum(item) = &target.item
        && item.variant_list().is_none_or(|list| {
            list.variants()
                .any(|variant| variant.name().is_none_or(|own| plain(own.text()) == name))
        })
    {
        return None;
    }
    index
        .functions()
        .iter()
        .filter(|function| {
            plain(&function.name) == name
                && matches!(&function.item.container, FunctionContainer::Inherent { self_ty }
                    if target.is_spelled(self_ty))
        })
        .filter_map(|function| function_of(function, target, names, index))
        .find(|function| visible_from(&function.item, &function.module, from))
}

/// The `from_str` of the `impl` of the standard `FromStr` for `target`. A type
/// without parameters has one.
fn standard_from_str(target: &Declared, names: &Names, index: &RustIndex) -> Option<Function> {
    index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "from_str"
                && matches!(&function.item.container, FunctionContainer::TraitImpl { self_ty, .. }
                    if target.is_spelled(self_ty))
        })
        .filter_map(|function| function_of(function, target, names, index))
        .find(|function| {
            function.container.as_ref().is_some_and(|(container, _)| {
                names.is_standard(container, &function.module, &["str", "FromStr"])
            })
        })
}

impl Function {
    /// The declaration of the type this function returns, itself or by
    /// reference.
    pub(super) fn returned(&self, names: &Names) -> Option<Declared> {
        if self.item.async_token().is_some() || !names.is_built_in(&self.item, &self.module) {
            return None;
        }
        let mut returned = self.item.ret_type()?.ty()?;
        while let ast::Type::RefType(reference) = &returned {
            returned = reference.ty()?;
        }
        let path = type_path(&returned)?;
        match (path.as_slice(), &self.container) {
            ([own], Some((_, target))) if own == "Self" => Some(target.clone()),
            _ if Generics::of(&self.item).leave(&path) => names.type_named(&self.module, &path),
            _ => None,
        }
    }

    /// The declaration of `E` in the `Result<_, E>` this function returns.
    fn error(&self, names: &Names) -> Option<Declared> {
        if self.item.async_token().is_some() || !names.is_built_in(&self.item, &self.module) {
            return None;
        }
        let generics = Generics::of(&self.item);
        let returned = self.item.ret_type()?.ty()?;
        let ErrorType::Spelled(error, module) =
            result_error(&returned, &self.module, &generics, names, MAX_ALIASES)?
        else {
            return None;
        };
        let path = type_path(&error)?;
        match (path.as_slice(), &self.container) {
            ([own], Some((_, target))) if own == "Self" => Some(target.clone()),
            ([own, name], Some((container, _))) if own == "Self" && name == "Err" => {
                let assigned = associated_error(container, names, &self.module)?;
                names.type_named(&self.module, &type_path(&assigned)?)
            }
            _ => names.type_named(&module, &path),
        }
    }
}

impl Generics {
    fn of(item: &impl HasGenericParams) -> Self {
        Self(
            item.generic_param_list()
                .into_iter()
                .flat_map(|list| list.generic_params())
                .filter_map(|param| match param {
                    ast::GenericParam::TypeParam(param) => param.name(),
                    ast::GenericParam::ConstParam(param) => param.name(),
                    ast::GenericParam::LifetimeParam(_) => None,
                })
                .map(|name| plain(name.text()))
                .collect(),
        )
    }

    /// Whether no parameter gives `path` its first name.
    fn leave(&self, path: &[String]) -> bool {
        path.first().is_some_and(|first| !self.0.contains(first))
    }
}

/// The `E` of a `Result<_, E>`: a type as a module spells it, or a parameter of
/// the function or alias that spells the `Result`.
enum ErrorType {
    Spelled(ast::Type, Rc<Module>),
    Parameter(String),
}

impl ErrorType {
    /// `None` for a type that holds a parameter without being one.
    fn read(ty: ast::Type, module: &Rc<Module>, generics: &Generics) -> Option<Self> {
        let path = type_path(&ty)?;
        match path.as_slice() {
            [name] if !generics.leave(&path) => Some(Self::Parameter(name.clone())),
            _ => generics
                .leave(&path)
                .then(|| Self::Spelled(ty, Rc::clone(module))),
        }
    }
}

/// `E` of a type that is the standard `Result<_, E>`, itself or through aliases.
fn result_error(
    ty: &ast::Type,
    module: &Rc<Module>,
    generics: &Generics,
    names: &Names,
    aliases: usize,
) -> Option<ErrorType> {
    let ast::Type::PathType(returned) = ty else {
        return None;
    };
    let path = returned.path()?;
    let mut spelled = match path.qualifier() {
        Some(qualifier) => segments(&qualifier)?,
        None => Vec::new(),
    };
    let last = path.segment()?;
    if last.coloncolon_token().is_some() {
        return None;
    }
    spelled.push(plain(last.name_ref()?.text()));
    if !generics.leave(&spelled) {
        return None;
    }
    let mut arguments = Vec::new();
    for argument in last
        .syntax()
        .children()
        .find_map(ast::GenericArgList::cast)
        .into_iter()
        .flat_map(|list| list.generic_args())
    {
        match argument {
            ast::GenericArg::TypeArg(argument) => arguments.push(argument.ty()?),
            // Lifetimes come first and name no type.
            ast::GenericArg::LifetimeArg(_) => {}
            _ => return None,
        }
    }
    let target = match spelled.as_slice() {
        // The prelude's, when nothing in the module binds the name.
        [name] if name == "Result" => {
            match names.lookup(module, name, Namespace::Type, true, MAX_STEPS) {
                Lookup::Found(target) => target,
                Lookup::Absent => {
                    Target::Standard(["std", "result", "Result"].map(str::to_string).to_vec())
                }
                Lookup::Unknown => return None,
            }
        }
        path => names.path(module, path, Namespace::Type)?,
    };
    match target {
        Target::Standard(path)
            if matches!(
                path.join("::").as_str(),
                "std::result::Result" | "core::result::Result"
            ) =>
        {
            match arguments.as_slice() {
                [_, error] => ErrorType::read(error.clone(), module, generics),
                _ => None,
            }
        }
        Target::Item(declared) => {
            let ast::Item::TypeAlias(alias) = &declared.item else {
                return None;
            };
            let own = Generics::of(alias);
            let error = result_error(
                &alias.ty()?,
                &declared.module,
                &own,
                names,
                aliases.checked_sub(1)?,
            )?;
            let ErrorType::Parameter(name) = error else {
                return Some(error);
            };
            // `Result<T, E = Error>`: the argument, or the default beside it.
            let mut params = Vec::new();
            for param in alias.generic_param_list()?.generic_params() {
                match param {
                    ast::GenericParam::TypeParam(param) => params.push(param),
                    ast::GenericParam::LifetimeParam(_) => {}
                    _ => return None,
                }
            }
            let at = params
                .iter()
                .position(|param| param.name().is_some_and(|own| plain(own.text()) == name))?;
            match arguments.get(at) {
                Some(argument) => ErrorType::read(argument.clone(), module, generics),
                None => {
                    let default = params.get(at)?.default_type()?;
                    match ErrorType::read(default, &declared.module, &own)? {
                        ErrorType::Parameter(_) => None,
                        spelled => Some(spelled),
                    }
                }
            }
        }
        _ => None,
    }
}

/// `T` of the only `type Err = T;` in the `impl`, built as written.
fn associated_error(container: &ast::Impl, names: &Names, module: &Module) -> Option<ast::Type> {
    let list = container.assoc_item_list()?;
    let mut declared = list
        .assoc_items()
        .filter_map(|item| match item {
            ast::AssocItem::TypeAlias(alias) => Some(alias),
            _ => None,
        })
        .filter(|alias| alias.name().is_some_and(|name| name.text() == "Err"));
    let (Some(alias), None) = (declared.next(), declared.next()) else {
        return None;
    };
    if !names.is_built_in(&alias, module) {
        return None;
    }
    alias.ty()
}
