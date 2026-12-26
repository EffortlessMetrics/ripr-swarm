//! Turns the syntax of a function into what a typed run evaluates, or refuses
//! it.

use super::closures;
use super::context::{Context, Record, function_in, without_lifetimes};
use super::decimals::{self, FloatType};
use super::durations;
use super::imports::{Imports, declared_name, imported_in_a_block, means_another, of_the_library};
use super::inputs::default_value;
use super::lists;
use super::locals;
use super::parsing::wanted_type;
use super::values::{Data, IntType, Shape, Unlinked, prelude_variant};
use super::written;
use crate::analysis::syntax::{
    parse_clean_expression, parse_clean_source_file, parse_clean_source_file_memoized,
};
use ra_ap_syntax::ast::{
    self, ArithOp, BinaryOp, CmpOp, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams,
    HasLoopBody, HasName, LogicOp, UnaryOp,
};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};
use std::rc::Rc;
use std::time::Duration;

/// How deep the read nests, so neither the read nor the run can overflow the
/// stack.
const MAX_DEPTH: usize = 48;

/// The most functions one owner may reach.
const MAX_FUNCTIONS: usize = 16;

/// Whatever these write, the function goes on as it would without them.
const PRINT_MACROS: [&str; 4] = ["print", "println", "eprint", "eprintln"];
const LOG_MACROS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
const PANIC_MACROS: [&str; 4] = ["panic", "unreachable", "todo", "unimplemented"];

/// An owner and the functions it calls, the owner first.
pub(super) struct Program {
    pub(super) functions: Vec<Function>,
    names: Vec<String>,
    pub(super) unlinked: Unlinked,
}

/// A test, and the functions it calls that its program does not hold.
pub(super) struct Test {
    pub(super) body: Block,
    pub(super) functions: Vec<Function>,
}

pub(super) struct Function {
    pub(super) parameters: Vec<(Option<String>, Type)>,
    /// Which parameters are `&mut`, so that the caller sees what is left in
    /// them.
    pub(super) writes: Vec<bool>,
    pub(super) returns: Type,
    pub(super) body: Block,
}

/// A local, and the path to the part of it.
pub(super) struct Place {
    pub(super) local: String,
    pub(super) steps: Vec<Step>,
}

/// A declared type, as far as a run uses it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    Int(IntType),
    Float(FloatType),
    Bool,
    Char,
    /// `std::time::Duration`.
    Duration,
    Text,
    Tuple(Vec<Type>),
    Option(Box<Type>),
    /// `Result<T, E>`, or a `Result<T>` whose error is not known.
    Result(Box<[Type; 2]>),
    /// A slice or a `Vec`.
    List(Box<Type>),
    /// `[T; 3]`.
    Array(Box<Type>, usize),
    Record(String),
    /// An enum of the file.
    Enum(String),
    /// A type of the file that implements this trait of the file.
    Implementer(String),
    /// Any other type: a value keeps what is known of it.
    Other,
}

pub(super) struct Block {
    pub(super) statements: Vec<Statement>,
    pub(super) tail: Option<Box<Expression>>,
}

pub(super) enum Statement {
    /// And the block of a `let .. else`, which runs when the shape is another.
    Let(Pattern, Type, Expression, Option<Block>),
    Expression(Expression),
}

pub(super) enum Step {
    Field(String),
    Index(Box<Expression>),
}

pub(super) enum Expression {
    Constant(Data),
    Local(String),
    Typed(Type, Box<Expression>),
    /// To a number or a character.
    Cast(Type, Box<Expression>),
    /// `f64::from(..)`.
    Convert(Type, Box<Expression>),
    /// `u8::try_from(..)`.
    Fit(IntType, Box<Expression>),
    /// `text.parse()`, and the type it makes.
    Parse(Type, Box<Expression>),
    Negate(Box<Expression>),
    Not(Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
    Compare(CmpOp, Box<Expression>, Box<Expression>),
    Arithmetic(ArithOp, Box<Expression>, Box<Expression>),
    /// The same where a type of the file implements the operator: the places
    /// of the functions, by the type on the left.
    Operator(
        ArithOp,
        Box<Expression>,
        Box<Expression>,
        Vec<(String, Option<usize>)>,
    ),
    /// A place, and the value it takes.
    Assign(Place, Option<ArithOp>, Box<Expression>),
    /// `let pattern = value` as a condition.
    Matches(Pattern, Box<Expression>),
    If(Box<Expression>, Block, Option<Box<Expression>>),
    Match(Box<Expression>, Vec<Arm>),
    Block(Block),
    While(Box<Expression>, Block),
    Loop(Block),
    For(Pattern, Box<Expression>, Block),
    /// `start..end`, read only as what a `for` runs over.
    Range(Box<Expression>, Box<Expression>, bool),
    Return(Option<Box<Expression>>),
    Try(Box<Expression>),
    Break,
    Continue,
    Part(Box<Expression>, Step),
    /// The fields spelled, and the value the others come from.
    Record(
        Rc<Shape>,
        Vec<(String, Expression)>,
        Option<Box<Expression>>,
    ),
    Tuple(Vec<Expression>),
    Array(Vec<Expression>),
    /// `[value; count]`.
    Repeat(Box<Expression>, Box<Expression>),
    Variant(&'static str, Option<Box<Expression>>),
    Call(usize, Vec<Expression>),
    /// `receiver.name(..)`, and the places of the functions it may run by the
    /// type of the receiver. One that is not read has none, and an empty type
    /// stands for all that are no record of the file. Last, where the receiver
    /// stands, for a function that writes it.
    Method(
        String,
        Box<Expression>,
        Vec<Expression>,
        Vec<(String, Option<usize>)>,
        Option<Place>,
    ),
    /// `&mut place` as an argument of a function that is read.
    Lent(Place),
    /// `receiver.name(..)` that changes a local or a part of it in place.
    Change(Place, String, Vec<Expression>),
    /// `sum()` or `product()`, and the type that is spelled for it.
    Total(ArithOp, Type, Box<Expression>),
    /// Only as the last argument of a method.
    Closure(Vec<(Pattern, Type)>, Box<Expression>),
    /// A closure that a local holds, in the place of one.
    Held(Rc<Expression>),
    /// A call of one.
    Apply(Rc<Expression>, Vec<Expression>),
    /// `u32::from_str_radix(..)`.
    Digits(IntType, Box<Expression>, Box<Expression>),
    /// The operands of `println!` or `log::debug!`.
    Dropped(Vec<Expression>),
    /// `format!`: the parts of the text, and the operands.
    Written(Vec<written::Part>, Vec<Expression>),
    /// `panic!` and the like.
    Panic,
    /// `whole[start..end]`, and whether the end belongs to it.
    Cut(Box<Expression>, [Option<Box<Expression>>; 2], bool),
    /// `Duration::from_millis(..)`, by the unit.
    Duration(&'static str, Box<Expression>),
    /// `assert!`, or `assert_eq!`/`assert_ne!` as the comparison it makes.
    Assert(Box<Expression>),
}

pub(super) struct Arm {
    pub(super) pattern: Pattern,
    pub(super) guard: Option<Expression>,
    pub(super) value: Expression,
}

pub(super) enum Pattern {
    Any,
    Name(String),
    /// A closed range of integers.
    Range(i128, i128),
    Exactly(Data),
    Either(Vec<Pattern>),
    Tuple(Vec<Pattern>),
    Record(String, Vec<(String, Pattern)>),
    Variant(&'static str, Option<Box<Pattern>>),
}

/// The functions read so far, `Row::new` for an associated one; a name keeps
/// its place while its body is read, so a function may call itself.
#[derive(Default)]
struct Library {
    names: Vec<String>,
    functions: Vec<Option<Function>>,
}

impl Program {
    /// The owner `text`, read with what `context` says of the names it uses.
    /// `None` for every shape the module documentation refuses.
    pub(super) fn read(text: &str, context: &Context<'_>, also: &[&str]) -> Option<Self> {
        let parse = parse_clean_source_file(text)?;
        let owner = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let mut library = Library::default();
        read_function(
            &owner,
            context.self_type(),
            context,
            &mut library,
            MAX_DEPTH,
        )?;
        let mut texts = vec![text, context.source(), context.names().aliased()];
        texts.extend(also);
        Some(Self {
            functions: library.functions.into_iter().collect::<Option<_>>()?,
            names: library.names,
            unlinked: Unlinked::over(&texts),
        })
    }

    /// A test that calls this program's owner, and no other function but those
    /// of the owner's file and the ones beside the test. `None` when anything
    /// in it is not read. The constants and the plain functions it names are
    /// read when `file` gives the source around it and what its imports mean.
    pub(super) fn read_test(
        &self,
        (name, text, line): (&str, &str, usize),
        file: Option<(&str, &Imports<'_>)>,
        context: &Context<'_>,
    ) -> Option<Test> {
        let placed = file.and_then(|(source, imports)| {
            let file = parse_clean_source_file_memoized(source)?.tree();
            let test = function_in(&file, name, text, (source, line))?;
            Some((test, imports))
        });
        let (test, imports) = match placed {
            Some((test, imports)) => (test, Some(imports)),
            None => {
                let file = parse_clean_source_file(text)?.tree();
                let test = file.syntax().descendants().find_map(ast::Fn::cast)?;
                (test, None)
            }
        };
        if test.async_token().is_some() || test.param_list()?.params().next().is_some() {
            return None;
        }
        // The program's functions keep their places; those read here follow.
        let known = self.names.len();
        let mut library = Library {
            names: self.names.clone(),
            functions: (0..known).map(|_| None).collect(),
        };
        let (mutable, _) = bound_names(test.syntax());
        let body = Reader {
            function: test.syntax().clone(),
            closures: Vec::new(),
            inner: None,
            context,
            self_type: None,
            mutable,
            lent: Vec::new(),
            library: &mut library,
            in_test: true,
            constants: constants_of(&test.body()?),
            imports,
            invocation: None,
            in_closure: false,
        }
        .block(&test.body()?, MAX_DEPTH)?;
        let functions = library.functions.into_iter().skip(known);
        Some(Test {
            body,
            functions: functions.collect::<Option<_>>()?,
        })
    }
}

/// Reads `function`, of `self_type` when it is an associated one, into
/// `library` and returns its place there.
fn read_function(
    function: &ast::Fn,
    self_type: Option<&str>,
    context: &Context<'_>,
    library: &mut Library,
    depth: usize,
) -> Option<usize> {
    if function.async_token().is_some()
        || function.gen_token().is_some()
        || !only_lifetimes(function.generic_param_list())
        || library.names.len() == MAX_FUNCTIONS
    {
        return None;
    }
    let place = library.names.len();
    let name = function.name()?.text().to_string();
    let name = match self_type {
        Some(ty) if place > 0 => format!("{ty}::{name}"),
        _ => name,
    };
    read_function_as(name, function, (self_type, None), context, library, depth)
}

/// Reads `function` under a name that finds it in the library. With `imports`
/// it stands beside a test, and its names mean what they mean there.
fn read_function_as(
    name: String,
    function: &ast::Fn,
    (self_type, imports): (Option<&str>, Option<&Imports<'_>>),
    context: &Context<'_>,
    library: &mut Library,
    depth: usize,
) -> Option<usize> {
    let place = library.names.len();
    library.names.push(name);
    library.functions.push(None);
    let list = function.param_list()?;
    let in_test = imports.is_some();
    let (mut mutable, names) = bound_names(function.syntax());
    let mut lent = Vec::new();
    let mut writes = Vec::new();
    if let Some(receiver) = list.self_param() {
        let by_reference = receiver.amp_token().is_some() && receiver.mut_token().is_some();
        if by_reference {
            lent.push("self".to_string());
        } else if receiver.mut_token().is_some() {
            mutable.push("self".to_string());
        }
        writes.push(by_reference);
    }
    for parameter in list.params() {
        let by_reference = is_lent(&parameter.ty()?);
        if by_reference && let ast::Pat::IdentPat(name) = parameter.pat()? {
            let name = name.name()?.text().to_string();
            // Another binding of the name would be written in its place.
            if names.iter().filter(|bound| **bound == name).count() > 1 {
                return None;
            }
            lent.push(name);
        }
        writes.push(by_reference);
    }
    let mut reader = Reader {
        function: function.syntax().clone(),
        closures: Vec::new(),
        // Its names would mean what they mean beside the test.
        inner: locals::inner_function(&function.body()?)
            .filter(|_| !in_test)
            .map(|inner| (inner, None)),
        context,
        self_type,
        mutable,
        lent,
        library,
        in_test,
        constants: constants_of(&function.body()?),
        imports,
        invocation: None,
        in_closure: false,
    };
    let mut parameters = Vec::new();
    if let Some(receiver) = list.self_param() {
        // `self: Box<Self>` is another type.
        if receiver.ty().is_some() {
            return None;
        }
        let ty = type_of_the_file(self_type?, context);
        parameters.push((Some("self".to_string()), ty));
    }
    for parameter in list.params() {
        let name = match reader.pattern(&parameter.pat()?)? {
            Pattern::Any => None,
            Pattern::Name(name) => Some(name),
            _ => return None,
        };
        let ty = match parameter.ty()? {
            ast::Type::RefType(reference) => reference.ty()?,
            ty => ty,
        };
        parameters.push((name, reader.declared(&ty)?));
    }
    let returns = match function.ret_type() {
        // A later write through it would change the argument.
        Some(returned) if is_lent(&returned.ty()?) => return None,
        Some(returned) => reader.declared(&returned.ty()?)?,
        None => Type::Other,
    };
    let body = reader.block(&function.body()?, depth)?;
    *library.functions.get_mut(place)? = Some(Function {
        parameters,
        writes,
        returns,
        body,
    });
    Some(place)
}

/// The constants among the statements of `body`, each of a name that nothing
/// else in it declares, and of a value that names no local.
fn constants_of(body: &ast::BlockExpr) -> Vec<ast::Const> {
    let Some(list) = body.stmt_list() else {
        return Vec::new();
    };
    let declared: Vec<String> = body
        .syntax()
        .descendants()
        .filter_map(ast::Item::cast)
        .filter_map(|item| declared_name(&item))
        .collect();
    let constants = list.statements().filter_map(|statement| {
        let ast::Stmt::Item(ast::Item::Const(item)) = statement else {
            return None;
        };
        let name = item.name()?.text().to_string();
        let alone = declared.iter().filter(|other| **other == name).count() == 1;
        let mut paths = item
            .body()?
            .syntax()
            .descendants()
            .filter_map(ast::Path::cast);
        let plain = item.attrs().next().is_none()
            && !starts_lower(&name)
            && paths.all(|path| {
                path.as_single_name_ref()
                    .is_none_or(|used| !starts_lower(used.text()) && used.text() != name)
            });
        (alone && plain).then_some(item)
    });
    constants.collect()
}

/// Whether nothing is generic but how long a reference lives.
fn only_lifetimes(parameters: Option<ast::GenericParamList>) -> bool {
    let mut parameters = parameters
        .into_iter()
        .flat_map(|list| list.generic_params());
    parameters.all(|parameter| matches!(parameter, ast::GenericParam::LifetimeParam(_)))
}

/// The names that `node` binds with `mut`, and every name it binds. A name that
/// a `match` or the like binds without it as well is none of the first: there
/// it may stand for a part of what it is taken from, and a write goes there.
pub(super) fn bound_names(node: &SyntaxNode) -> (Vec<String>, Vec<String>) {
    let mut mutable = Vec::new();
    let mut parts = Vec::new();
    let mut all = Vec::new();
    for bound in node.descendants().filter_map(ast::IdentPat::cast) {
        if let Some(name) = bound.name() {
            let name = name.text().to_string();
            if bound.mut_token().is_some() {
                mutable.push(name.clone());
            } else if !bound.syntax().parent().is_some_and(|holder| {
                ast::LetStmt::can_cast(holder.kind()) || ast::Param::can_cast(holder.kind())
            }) {
                parts.push(name.clone());
            }
            all.push(name);
        }
    }
    mutable.retain(|name| !parts.contains(name));
    (mutable, all)
}

fn is_lent(ty: &ast::Type) -> bool {
    matches!(ty, ast::Type::RefType(reference) if reference.mut_token().is_some())
}

/// The declared type, a shared reference as what it points to. `None` for
/// `&mut`, and for the 128-bit integers, whose results an `i128` does not hold.
pub(super) fn declared(
    ty: &ast::Type,
    self_type: Option<&str>,
    context: &Context<'_>,
) -> Option<Type> {
    // A part whose type is not read keeps what is known of its value.
    let within = |ty: &ast::Type| declared(ty, self_type, context).unwrap_or(Type::Other);
    Some(match ty {
        ast::Type::RefType(reference) if reference.mut_token().is_some() => return None,
        ast::Type::RefType(reference) => declared(&reference.ty()?, self_type, context)?,
        ast::Type::ParenType(inner) => declared(&inner.ty()?, self_type, context)?,
        ast::Type::SliceType(list) => {
            Type::List(Box::new(declared(&list.ty()?, self_type, context)?))
        }
        ast::Type::PathType(path) => {
            if let Some(part) = part_of(&path.path()?, "Vec") {
                return Some(Type::List(Box::new(declared(&part, self_type, context)?)));
            }
            // What it points to is owned or shared, and never written.
            for pointer in ["Box", "Rc", "Arc"] {
                if let Some(part) = part_of(&path.path()?, pointer) {
                    return Some(within(&part));
                }
            }
            if let Some(part) = part_of(&path.path()?, "Option") {
                return Some(Type::Option(Box::new(within(&part))));
            }
            if let Some((value, error)) = parts_of_a_result(&path.path()?) {
                let error = error.map_or(Type::Other, |error| within(&error));
                return Some(Type::Result(Box::new([within(&value), error])));
            }
            let name = without_lifetimes(&path.syntax().text().to_string());
            // Whether it is borrowed or owned is not kept: `==` does not see it.
            if ["Cow", "std::borrow::Cow"]
                .iter()
                .any(|cow| name.starts_with(&format!("{cow}<")))
            {
                return name.ends_with(", str>").then_some(Type::Text);
            }
            match name.as_str() {
                "bool" => Type::Bool,
                "char" => Type::Char,
                "Duration" | "std::time::Duration" | "core::time::Duration" => Type::Duration,
                "str" | "String" => Type::Text,
                "Self" => type_of_the_file(self_type?, context),
                name if IntType::named(name).is_some() => Type::Int(IntType::named(name)?),
                name if FloatType::named(name).is_some() => Type::Float(FloatType::named(name)?),
                "u128" | "i128" => return None,
                name if context.has_type(name) => type_of_the_file(name, context),
                _ => Type::Other,
            }
        }
        ast::Type::ArrayType(list) => match list.const_arg().and_then(|length| length.expr()) {
            Some(ast::Expr::Literal(length)) => {
                let length = constant(&length)?.index()?;
                Type::Array(Box::new(within(&list.ty()?)), length)
            }
            _ => Type::Other,
        },
        // A text is the only value that this takes and a run holds as one.
        ast::Type::ImplTraitType(_) => {
            let text = ty.syntax().text().to_string();
            match text.as_str() {
                "impl Into<String>" | "impl AsRef<str>" => Type::Text,
                _ => match iterated(ty) {
                    Some(item) => Type::List(Box::new(within(&item))),
                    None => implementer(ty, context),
                },
            }
        }
        ast::Type::DynTraitType(_) => implementer(ty, context),
        ast::Type::TupleType(parts) if parts.fields().next().is_some() => {
            Type::Tuple(parts.fields().map(|part| within(&part)).collect())
        }
        _ => Type::Other,
    })
}

/// The type or module that ends `path`.
fn holder<'n>(path: &'n str, self_type: Option<&'n str>) -> Option<&'n str> {
    match path.rsplit("::").next().unwrap_or(path).trim() {
        "Self" => self_type,
        last => Some(last),
    }
}

fn of_a_character(named: &ast::PathExpr) -> bool {
    let qualifier = named.path().and_then(|path| path.qualifier());
    qualifier.is_some_and(|holder| holder.syntax().text() == "char")
}

/// What names a method of the library in `map(str::len)`.
const LIBRARY_HOLDERS: [&str; 9] = [
    "Clone", "Option", "Result", "String", "ToOwned", "ToString", "Vec", "char", "str",
];

/// `Ordering::Less` and the two beside it.
fn ordering_variant(holder: &str, name: &str) -> Option<&'static str> {
    let holds = [
        "Ordering",
        "std::cmp::Ordering",
        "core::cmp::Ordering",
        "cmp::Ordering",
    ];
    (["Less", "Equal", "Greater"].into_iter())
        .find(|variant| *variant == name && holds.contains(&holder))
}

/// `T` of `impl Iterator<Item = T>` or `impl IntoIterator<Item = T>`, whose
/// values a run holds as a list.
fn iterated(ty: &ast::Type) -> Option<ast::Type> {
    let text: String = ty.syntax().text().to_string().split_whitespace().collect();
    let one_bound =
        text.starts_with("implIterator<Item=") || text.starts_with("implIntoIterator<Item=");
    let mut items = ty
        .syntax()
        .descendants()
        .filter_map(ast::AssocTypeArg::cast);
    let item = items.next()?.ty()?;
    let whole = text.ends_with(&format!("<Item={}>", item.syntax().text()).replace(' ', ""));
    (one_bound && whole).then_some(item)
}

/// `impl Shape` or `dyn Shape`, for a trait of the file.
fn implementer(ty: &ast::Type, context: &Context<'_>) -> Type {
    let text = ty.syntax().text().to_string();
    match text.split_once(' ') {
        Some((_, name)) if !context.implementers(name).is_empty() => {
            Type::Implementer(name.to_string())
        }
        _ => Type::Other,
    }
}

/// The method that an operator calls on a type of the file.
fn operator_method(op: ArithOp) -> &'static str {
    match op {
        ArithOp::Add => "add",
        ArithOp::Sub => "sub",
        ArithOp::Mul => "mul",
        ArithOp::Div => "div",
        ArithOp::Rem => "rem",
        ArithOp::Shl => "shl",
        ArithOp::Shr => "shr",
        ArithOp::BitXor => "bitxor",
        ArithOp::BitOr => "bitor",
        ArithOp::BitAnd => "bitand",
    }
}

/// `Rc` for `std::rc::Rc`.
fn without_the_library(path: &str) -> &str {
    [
        "std::rc::",
        "std::sync::",
        "std::borrow::",
        "std::boxed::",
        "std::vec::",
        "std::time::",
        "core::time::",
    ]
    .into_iter()
    .find_map(|module| path.strip_prefix(module))
    .unwrap_or(path)
}

/// A struct or an enum; a value of a type that is not read fits neither.
pub(super) fn type_of_the_file(name: &str, context: &Context<'_>) -> Type {
    if context.variants(name).is_some() {
        Type::Enum(name.to_string())
    } else {
        Type::Record(name.to_string())
    }
}

/// The `T` of `Vec<T>`, for `Vec` as the `name`.
fn part_of(path: &ast::Path, name: &str) -> Option<ast::Type> {
    let segment = path.segment()?;
    let text = path.syntax().text().to_string();
    if path.qualifier().is_some() && without_the_library(&text) == text
        || segment.name_ref()?.text() != name
    {
        return None;
    }
    let mut arguments = segment.generic_arg_list()?.generic_args();
    let ast::GenericArg::TypeArg(part) = arguments.next()? else {
        return None;
    };
    arguments.next().is_none().then(|| part.ty()).flatten()
}

/// `Box<dyn Error>`. Only its text can be read, which is the text of what was
/// boxed.
fn is_any_error(ty: &ast::Type) -> bool {
    let text = ty.syntax().text().to_string();
    let inside = text.strip_prefix("Box<dyn ").unwrap_or_default();
    ["Error", "std::error::Error"].iter().any(|error| {
        let rest = inside.strip_prefix(error);
        rest.is_some_and(|rest| rest.starts_with(['>', ' ']))
    })
}

/// The two parts of `Result<T, E>`. An alias that a file or a library gives the
/// same name takes `T` alone.
fn parts_of_a_result(path: &ast::Path) -> Option<(ast::Type, Option<ast::Type>)> {
    let segment = path.segment()?;
    if path.qualifier().is_some() || segment.name_ref()?.text() != "Result" {
        return None;
    }
    let arguments = segment.generic_arg_list()?.generic_args();
    let arguments = arguments.map(|argument| match argument {
        ast::GenericArg::TypeArg(part) => part.ty(),
        _ => None,
    });
    let mut parts = arguments.collect::<Option<Vec<_>>>()?.into_iter();
    let found = (parts.next()?, parts.next());
    parts.next().is_none().then_some(found)
}

struct Reader<'a, 'c> {
    /// The whole function that is read.
    function: SyntaxNode,
    /// The closures that the locals of the blocks around hold.
    closures: Vec<(String, Rc<Expression>)>,
    /// The function that the body declares, and its place once it is read.
    inner: Option<(ast::Fn, Option<usize>)>,
    context: &'a Context<'c>,
    /// The type of the `impl` around the function.
    self_type: Option<&'a str>,
    library: &'a mut Library,
    /// Assertions are read in a test, and no function but the owner is.
    in_test: bool,
    /// The constants that the body itself declares.
    constants: Vec<ast::Const>,
    /// What the names of constants and functions in a test mean.
    imports: Option<&'a Imports<'a>>,
    /// The macro call whose operands are read. They are parsed by themselves,
    /// so the names in them are looked up from here.
    invocation: Option<SyntaxNode>,
    /// In a closure, which may not assign: an iterator runs it later, or not
    /// at all.
    in_closure: bool,
    /// The names bound with `mut`. A name that is written without it stands
    /// for a part of something else.
    mutable: Vec<String>,
    /// The `&mut` parameters, `self` included.
    lent: Vec<String>,
}

impl Reader<'_, '_> {
    fn declared(&self, ty: &ast::Type) -> Option<Type> {
        declared(ty, self.self_type, self.context)
    }

    fn block(&mut self, block: &ast::BlockExpr, depth: usize) -> Option<Block> {
        let outer = self.closures.len();
        let read = self.statements(block, depth);
        self.closures.truncate(outer);
        read
    }

    fn statements(&mut self, block: &ast::BlockExpr, depth: usize) -> Option<Block> {
        let depth = depth.checked_sub(1)?;
        if block.modifier().is_some() {
            return None;
        }
        let list = block.stmt_list()?;
        let mut statements = Vec::new();
        for statement in list.statements() {
            statements.push(match statement {
                ast::Stmt::LetStmt(statement) => {
                    if has_attribute(statement.syntax()) {
                        return None;
                    }
                    if let Some(ast::Expr::ClosureExpr(closure)) = statement.initializer() {
                        self.hold(&statement, &closure, depth)?;
                        continue;
                    }
                    let otherwise = match statement.let_else() {
                        Some(otherwise) => Some(self.block(&otherwise.block_expr()?, depth)?),
                        None => None,
                    };
                    let declared = match statement.ty() {
                        Some(ty) => self.declared(&ty)?,
                        None => Type::Other,
                    };
                    let value = self.expression(&statement.initializer()?, depth)?;
                    let pattern = self.pattern(&statement.pat()?)?;
                    Statement::Let(pattern, declared, value, otherwise)
                }
                ast::Stmt::ExprStmt(statement) => {
                    Statement::Expression(self.expression(&statement.expr()?, depth)?)
                }
                ast::Stmt::Item(ast::Item::Use(item))
                    if self.in_test && self.invocation.is_none() && imports_plain_names(&item) =>
                {
                    continue;
                }
                // Its value is read where its name is.
                ast::Stmt::Item(ast::Item::Const(item)) if self.holds_constant(&item) => continue,
                ast::Stmt::Item(ast::Item::Fn(item))
                    if (self.inner.as_ref()).is_some_and(|(inner, _)| *inner == item) =>
                {
                    continue;
                }
                ast::Stmt::Item(_) => return None,
            });
        }
        let tail = match list.tail_expr() {
            Some(tail) => Some(Box::new(self.expression(&tail, depth)?)),
            None => None,
        };
        Some(Block { statements, tail })
    }

    /// `let name = |..| ..;`, which is read again where the name is called.
    fn hold(
        &mut self,
        statement: &ast::LetStmt,
        closure: &ast::ClosureExpr,
        depth: usize,
    ) -> Option<()> {
        let ast::Pat::IdentPat(name) = statement.pat()? else {
            return None;
        };
        let name = name.name()?.text().to_string();
        if statement.ty().is_some() || !locals::stands_still(&self.function, &name, closure) {
            return None;
        }
        let read = self.closure(closure, depth)?;
        self.closures.push((name, Rc::new(read)));
        Some(())
    }

    fn held(&self, name: &str) -> Option<Rc<Expression>> {
        let mut held = self.closures.iter();
        let (_, closure) = held.find(|(held, _)| held == name)?;
        Some(Rc::clone(closure))
    }

    fn holds_constant(&self, item: &ast::Const) -> bool {
        self.constants.iter().any(|held| held == item)
    }

    fn boxed(&mut self, expression: Option<ast::Expr>, depth: usize) -> Option<Box<Expression>> {
        self.expression(&expression?, depth).map(Box::new)
    }

    fn all(
        &mut self,
        expressions: impl Iterator<Item = ast::Expr>,
        depth: usize,
    ) -> Option<Vec<Expression>> {
        expressions
            .map(|expression| self.expression(&expression, depth))
            .collect()
    }

    fn expression(&mut self, expression: &ast::Expr, depth: usize) -> Option<Expression> {
        let depth = depth.checked_sub(1)?;
        if has_attribute(expression.syntax()) {
            return None;
        }
        Some(match expression {
            ast::Expr::Literal(literal) => Expression::Constant(constant(literal)?),
            ast::Expr::PathExpr(path) => {
                if self.keeps_what_is_lent(path) {
                    return None;
                }
                self.path(&path.path()?, depth)?
            }
            ast::Expr::ParenExpr(inner) => self.expression(&inner.expr()?, depth)?,
            // A shared reference reads as what it points to.
            ast::Expr::RefExpr(inner) => {
                if inner.mut_token().is_some() || inner.raw_token().is_some() {
                    return None;
                }
                self.expression(&inner.expr()?, depth)?
            }
            ast::Expr::PrefixExpr(prefix) => {
                let inner = self.boxed(prefix.expr(), depth)?;
                match prefix.op_kind()? {
                    UnaryOp::Neg => Expression::Negate(inner),
                    UnaryOp::Not => Expression::Not(inner),
                    UnaryOp::Deref => *inner,
                }
            }
            ast::Expr::BinExpr(binary) => self.binary(binary, depth)?,
            ast::Expr::CastExpr(cast) => {
                Expression::Cast(self.declared(&cast.ty()?)?, self.boxed(cast.expr(), depth)?)
            }
            ast::Expr::BlockExpr(block) if block.label().is_none() => {
                Expression::Block(self.block(block, depth)?)
            }
            ast::Expr::LetExpr(condition) => Expression::Matches(
                self.pattern(&condition.pat()?)?,
                self.boxed(condition.expr(), depth)?,
            ),
            ast::Expr::IfExpr(branch) => {
                let otherwise = match branch.else_branch() {
                    Some(ast::ElseBranch::Block(block)) => {
                        Some(Box::new(Expression::Block(self.block(&block, depth)?)))
                    }
                    Some(ast::ElseBranch::IfExpr(next)) => {
                        Some(Box::new(self.expression(&next.into(), depth)?))
                    }
                    None => None,
                };
                Expression::If(
                    self.boxed(branch.condition(), depth)?,
                    self.block(&branch.then_branch()?, depth)?,
                    otherwise,
                )
            }
            ast::Expr::MatchExpr(matched) => {
                let subject = self.boxed(matched.expr(), depth)?;
                let mut arms = Vec::new();
                for arm in matched.match_arm_list()?.arms() {
                    if has_attribute(arm.syntax()) {
                        return None;
                    }
                    arms.push(Arm {
                        pattern: self.pattern(&arm.pat()?)?,
                        guard: match arm.guard() {
                            Some(guard) => Some(self.expression(&guard.condition()?, depth)?),
                            None => None,
                        },
                        value: self.expression(&arm.expr()?, depth)?,
                    });
                }
                Expression::Match(subject, arms)
            }
            ast::Expr::WhileExpr(repeated) if repeated.label().is_none() => Expression::While(
                self.boxed(repeated.condition(), depth)?,
                self.block(&repeated.loop_body()?, depth)?,
            ),
            ast::Expr::LoopExpr(repeated) if repeated.label().is_none() => {
                Expression::Loop(self.block(&repeated.loop_body()?, depth)?)
            }
            ast::Expr::ForExpr(repeated) if repeated.label().is_none() => Expression::For(
                self.pattern(&repeated.pat()?)?,
                self.iterable(&repeated.iterable()?, depth)?,
                self.block(&repeated.loop_body()?, depth)?,
            ),
            ast::Expr::ReturnExpr(returned) => Expression::Return(match returned.expr() {
                Some(value) => Some(self.boxed(Some(value), depth)?),
                None => None,
            }),
            ast::Expr::TryExpr(tried) => Expression::Try(self.boxed(tried.expr(), depth)?),
            ast::Expr::BreakExpr(left) if left.expr().is_none() && left.lifetime().is_none() => {
                Expression::Break
            }
            ast::Expr::ContinueExpr(next) if next.lifetime().is_none() => Expression::Continue,
            ast::Expr::FieldExpr(field) => Expression::Part(
                self.boxed(field.expr(), depth)?,
                Step::Field(field_name(&field.name_ref()?)),
            ),
            ast::Expr::IndexExpr(index) => {
                let whole = self.boxed(index.base(), depth)?;
                match index.index()? {
                    ast::Expr::RangeExpr(range) => self.cut(whole, &range, depth)?,
                    at => Expression::Part(whole, Step::Index(self.boxed(Some(at), depth)?)),
                }
            }
            ast::Expr::TupleExpr(tuple) => Expression::Tuple(self.all(tuple.fields(), depth)?),
            ast::Expr::ArrayExpr(array) if array.semicolon_token().is_none() => {
                Expression::Array(self.all(array.exprs(), depth)?)
            }
            ast::Expr::ArrayExpr(array) => {
                let mut parts = array.exprs();
                Expression::Repeat(
                    self.boxed(parts.next(), depth)?,
                    self.boxed(parts.next(), depth)?,
                )
            }
            ast::Expr::RecordExpr(record) => self.record(record, depth)?,
            ast::Expr::CallExpr(call) => self.call(call, depth)?,
            ast::Expr::MethodCallExpr(call) => self.method(call, depth)?,
            ast::Expr::MacroExpr(invoked) => self.invocation(&invoked.macro_call()?, depth)?,
            _ => return None,
        })
    }

    fn cut(
        &mut self,
        whole: Box<Expression>,
        range: &ast::RangeExpr,
        depth: usize,
    ) -> Option<Expression> {
        use ra_ap_syntax::ast::RangeItem;
        let mut bound = |bound: Option<ast::Expr>| {
            Some(match bound {
                Some(bound) => Some(self.boxed(Some(bound), depth)?),
                None => None,
            })
        };
        let bounds = [bound(range.start())?, bound(range.end())?];
        let inclusive = range.op_kind()? == ast::RangeOp::Inclusive;
        Some(Expression::Cut(whole, bounds, inclusive))
    }

    /// What a `for` runs over: a range, or a value that is an array.
    fn iterable(&mut self, iterable: &ast::Expr, depth: usize) -> Option<Box<Expression>> {
        use ra_ap_syntax::ast::RangeItem;
        Some(match iterable {
            ast::Expr::ParenExpr(inner) => self.iterable(&inner.expr()?, depth.checked_sub(1)?)?,
            ast::Expr::RangeExpr(range) => Box::new(Expression::Range(
                self.boxed(range.start(), depth)?,
                self.boxed(range.end(), depth)?,
                range.op_kind()? == ast::RangeOp::Inclusive,
            )),
            other => self.boxed(Some(other.clone()), depth)?,
        })
    }

    /// Whether `path` is a `&mut` parameter that something else holds from
    /// here on, as in `let mut row = self`. A write to that is one to what the
    /// parameter points to.
    fn keeps_what_is_lent(&self, path: &ast::PathExpr) -> bool {
        let name = path.path().map(|path| path.syntax().text().to_string());
        if !name.is_some_and(|name| self.lent.contains(&name)) {
            return false;
        }
        let mut holders = path.syntax().ancestors().skip(1);
        let holder = holders.find(|node| !ast::ParenExpr::can_cast(node.kind()));
        // The operand of a macro is parsed alone.
        let Some(holder) = holder else {
            return false;
        };
        !match holder.kind() {
            SyntaxKind::BIN_EXPR => ast::BinExpr::cast(holder)
                .and_then(|binary| binary.op_kind())
                .is_some_and(|op| !matches!(op, BinaryOp::Assignment { .. })),
            // What the function returns is no `&mut`.
            SyntaxKind::STMT_LIST => {
                let body = holder.parent().and_then(|block| block.parent());
                body.is_some_and(|body| ast::Fn::can_cast(body.kind()))
            }
            kind => matches!(
                kind,
                SyntaxKind::FIELD_EXPR
                    | SyntaxKind::INDEX_EXPR
                    | SyntaxKind::METHOD_CALL_EXPR
                    | SyntaxKind::PREFIX_EXPR
                    | SyntaxKind::MATCH_EXPR
                    | SyntaxKind::LET_EXPR
                    | SyntaxKind::RETURN_EXPR
            ),
        }
    }

    fn path(&mut self, path: &ast::Path, depth: usize) -> Option<Expression> {
        if let Some(name) = path.as_single_name_ref() {
            let name = name.text().to_string();
            if let Some(variant) = prelude_variant(&name) {
                return (variant == "None").then_some(Expression::Variant(variant, None));
            }
            // A record without fields.
            if let Some(record) = self.context.record(&name)
                && record.fields().is_empty()
            {
                return Some(Expression::Record(record.shape(), Vec::new(), None));
            }
            let own = |item: &&ast::Const| item.name().is_some_and(|held| held.text() == name);
            if let Some(item) = self.constants.iter().find(own).cloned() {
                return self.constant((item.ty()?, item.body()?), depth);
            }
            if self.in_test {
                if starts_lower(&name) && !imported_in_a_block(&self.node_of(path), &name) {
                    return Some(Expression::Local(name));
                }
                return self.imported(path, depth);
            }
            if starts_lower(&name) {
                return Some(Expression::Local(name));
            }
            return self.constant(self.context.constant(&name)?, depth);
        }
        if path.segment()?.self_token().is_some() && path.qualifier().is_none() {
            return Some(Expression::Local("self".to_string()));
        }
        if let Some(variant) = self.variant(path) {
            let unit = variant.fields().is_empty();
            return unit.then(|| Expression::Record(variant.shape(), Vec::new(), None));
        }
        // `i32::MAX`.
        let qualifier = path.qualifier()?.syntax().text().to_string();
        let name = path.segment()?.name_ref()?.text().to_string();
        let holder = match (qualifier.as_str(), self.self_type) {
            ("Self", Some(ty)) => ty,
            _ => qualifier.as_str(),
        };
        if !self.in_test
            && let Some(found) = self.context.associated_constant(holder, &name)
        {
            return self.constant(found, depth);
        }
        if name == "ZERO" && without_the_library(&qualifier) == "Duration" {
            return Some(Expression::Constant(Data::Duration(Duration::ZERO)));
        }
        if let Some(variant) = ordering_variant(&qualifier, &name) {
            return Some(Expression::Variant(variant, None));
        }
        if let Some(value) = decimals::constant(&qualifier, &name) {
            return Some(Expression::Constant(value));
        }
        let Some(ty) = IntType::named(&qualifier) else {
            return self.imported(path, depth);
        };
        let value = match name.as_str() {
            "MAX" => ty.limits()?.1,
            "MIN" => ty.limits()?.0,
            _ => return None,
        };
        Some(Expression::Constant(Data::Int(value, Some(ty))))
    }

    /// Where the names of `path` are looked up.
    fn node_of(&self, path: &ast::Path) -> SyntaxNode {
        let node = self.invocation.as_ref().unwrap_or(path.syntax());
        node.clone()
    }

    /// A constant of the owner's file that a test names.
    fn imported(&mut self, path: &ast::Path, depth: usize) -> Option<Expression> {
        let node = self.node_of(path);
        let found = self
            .imports
            .filter(|_| self.in_test)?
            .constant(path, &node)?;
        // Its value is written in the owner's file, not in the test.
        self.in_test = false;
        let read = self.constant(found, depth);
        self.in_test = true;
        read
    }

    fn constant(
        &mut self,
        (ty, value): (ast::Type, ast::Expr),
        depth: usize,
    ) -> Option<Expression> {
        let ty = self.declared(&ty)?;
        Some(Expression::Typed(ty, self.boxed(Some(value), depth)?))
    }

    fn binary(&mut self, binary: &ast::BinExpr, depth: usize) -> Option<Expression> {
        let right = self.boxed(binary.rhs(), depth)?;
        if let BinaryOp::Assignment { op } = binary.op_kind()? {
            let left = binary.lhs()?;
            let through = matches!(left, ast::Expr::PrefixExpr(_));
            let place = self.place(left, depth)?;
            // `v = other` lets a `&mut` parameter stand for something else.
            if !through && place.steps.is_empty() && self.lent.contains(&place.local) {
                return None;
            }
            return Some(Expression::Assign(place, op, right));
        }
        let left = self.boxed(binary.lhs(), depth)?;
        Some(match binary.op_kind()? {
            BinaryOp::LogicOp(LogicOp::And) => Expression::And(left, right),
            BinaryOp::LogicOp(LogicOp::Or) => Expression::Or(left, right),
            BinaryOp::CmpOp(op) => Expression::Compare(op, left, right),
            BinaryOp::ArithOp(op) => {
                let places = self.places(operator_method(op), depth);
                // `&a + &b` calls another function than `a + b`, and a value
                // here does not say whether it is behind a reference.
                let by_reference = |(ty, _): &(String, Option<usize>)| {
                    ty.strip_prefix('&')
                        .is_some_and(|ty| places.iter().any(|(other, _)| other == ty.trim()))
                };
                if places.iter().any(by_reference) {
                    return None;
                }
                if places.is_empty() {
                    Expression::Arithmetic(op, left, right)
                } else {
                    Expression::Operator(op, left, right, places)
                }
            }
            BinaryOp::Assignment { .. } => return None,
        })
    }

    /// The local an assignment writes, and the path to the part of it.
    fn place(&mut self, mut target: ast::Expr, depth: usize) -> Option<Place> {
        if self.in_closure {
            return None;
        }
        let mut steps = Vec::new();
        loop {
            target = match target {
                ast::Expr::ParenExpr(inner) => inner.expr()?,
                ast::Expr::PrefixExpr(prefix) if prefix.op_kind()? == UnaryOp::Deref => {
                    prefix.expr()?
                }
                ast::Expr::FieldExpr(field) => {
                    steps.push(Step::Field(field_name(&field.name_ref()?)));
                    field.expr()?
                }
                ast::Expr::IndexExpr(index) => {
                    let at = self.boxed(index.index(), depth)?;
                    // The place is looked up more than once.
                    if !is_calm(&at) {
                        return None;
                    }
                    steps.push(Step::Index(at));
                    index.base()?
                }
                ast::Expr::PathExpr(path) => {
                    steps.reverse();
                    let local = path.path()?.as_single_name_ref()?.text().to_string();
                    let written = self.mutable.contains(&local) || self.lent.contains(&local);
                    return written.then_some(Place { local, steps });
                }
                _ => return None,
            };
        }
    }

    /// The record type a literal or pattern names, `Self` included.
    fn record_name(&self, path: &ast::Path) -> Option<String> {
        let name = path.segment()?.name_ref()?.text().to_string();
        if name == "Self" {
            return self.self_type.map(str::to_string);
        }
        Some(name)
    }

    fn declaration(&self, path: &ast::Path) -> Option<Record> {
        self.variant(path)
            .or_else(|| self.context.record(&self.record_name(path)?))
    }

    /// The variant that `Kind::Variant` names, `Self::Variant` included.
    fn variant(&self, path: &ast::Path) -> Option<Record> {
        let ty = self.record_name(&path.qualifier()?)?;
        let name = path.segment()?.name_ref()?.text().to_string();
        self.context.variant(&ty, &name)
    }

    fn record(&mut self, record: &ast::RecordExpr, depth: usize) -> Option<Expression> {
        let declaration = self.declaration(&record.path()?)?;
        let list = record.record_expr_field_list()?;
        let mut fields = Vec::new();
        for field in list.fields() {
            if has_attribute(field.syntax()) {
                return None;
            }
            let name = field.field_name()?;
            let name = name.text().trim_start_matches("r#").to_string();
            let value = field.expr()?;
            let value = if value.syntax().text() == "Default::default()" {
                let (_, ty) = declaration
                    .fields()
                    .iter()
                    .find(|(held, _)| *held == name)?;
                self.default_of(&self.declared(ty)?, depth)?
            } else {
                self.expression(&value, depth)?
            };
            fields.push((name.clone(), self.field(&declaration, &name, value)?));
        }
        let rest = match (list.spread(), list.dotdot_token()) {
            (Some(rest), _) if rest.syntax().text() == "Default::default()" => {
                let shape = declaration.shape();
                if shape.variant_of.is_some() {
                    return None;
                }
                let call = self.default_of(&Type::Record(shape.name.clone()), depth)?;
                Some(Box::new(call))
            }
            (Some(rest), _) => Some(self.boxed(Some(rest), depth)?),
            (None, Some(_)) => return None,
            (None, None) => None,
        };
        Some(Expression::Record(declaration.shape(), fields, rest))
    }

    /// What `Default` gives for the type: by its own function, or derived.
    fn default_of(&mut self, ty: &Type, depth: usize) -> Option<Expression> {
        if let Type::Record(name) | Type::Enum(name) = ty
            && let Some(function) = self.context.associated(name, "default")
        {
            let place = self.member(name, &function, depth)?;
            return Some(Expression::Call(place, Vec::new()));
        }
        Some(Expression::Constant(default_value(ty, self.context)?))
    }

    /// `value` held to the type that `declaration` gives `field`.
    fn field(&self, declaration: &Record, field: &str, value: Expression) -> Option<Expression> {
        let (_, ty) = declaration
            .fields()
            .iter()
            .find(|(name, _)| name == field)?;
        Some(Expression::Typed(
            self.declared(&ty.clone())?,
            Box::new(value),
        ))
    }

    /// `Meters(3)`.
    fn by_position(&self, declaration: &Record, arguments: Vec<Expression>) -> Option<Expression> {
        let fields = arguments.into_iter().enumerate().map(|(at, value)| {
            let name = at.to_string();
            Some((name.clone(), self.field(declaration, &name, value)?))
        });
        let fields = fields.collect::<Option<Vec<_>>>()?;
        Some(Expression::Record(declaration.shape(), fields, None))
    }

    fn call(&mut self, call: &ast::CallExpr, depth: usize) -> Option<Expression> {
        let ast::Expr::PathExpr(callee) = call.expr()? else {
            return None;
        };
        let path = callee.path()?;
        if let Some(value) = self.kept_from_view(&path, call, depth) {
            return Some(value);
        }
        let arguments = call.arg_list()?.args();
        let mut arguments = arguments
            .map(|argument| self.argument(&argument, depth))
            .collect::<Option<Vec<_>>>()?;
        let segment = path.segment()?;
        if segment.generic_arg_list().is_some() {
            return None;
        }
        let name = segment.name_ref()?.text().to_string();
        let qualifier = path
            .qualifier()
            .map(|qualifier| qualifier.syntax().text().to_string());
        if qualifier.is_none()
            && let Some(closure) = self.held(&name)
        {
            return Some(Expression::Apply(closure, arguments));
        }
        let lends = arguments
            .iter()
            .any(|held| matches!(held, Expression::Lent(_)));
        if let Some(variant) = self.variant(&path) {
            if lends {
                return None;
            }
            return self.by_position(&variant, arguments);
        }
        if let Some(qualifier) = &qualifier {
            let argument = |arguments: &mut Vec<Expression>| {
                let argument = arguments.pop()?;
                arguments.is_empty().then(|| Box::new(argument))
            };
            if name == "try_from"
                && let Some(ty) = IntType::named(qualifier)
            {
                return Some(Expression::Fit(ty, argument(&mut arguments)?));
            }
            if name == "from_str_radix"
                && let Some(ty) = IntType::named(qualifier)
            {
                let radix = Box::new(arguments.pop()?);
                return Some(Expression::Digits(ty, argument(&mut arguments)?, radix));
            }
            if name == "from" {
                if let Some(ty) = IntType::named(qualifier) {
                    let argument = argument(&mut arguments)?;
                    return Some(Expression::Convert(Type::Int(ty), argument));
                }
                if let Some(ty) = FloatType::named(qualifier) {
                    let argument = argument(&mut arguments)?;
                    return Some(Expression::Convert(Type::Float(ty), argument));
                }
                if qualifier == "char" {
                    let argument = argument(&mut arguments)?;
                    return Some(Expression::Convert(Type::Char, argument));
                }
                if qualifier == "String" {
                    return Some(Expression::Typed(Type::Text, argument(&mut arguments)?));
                }
            }
            let pointer = without_the_library(qualifier);
            if pointer == "Duration" && arguments.len() == 1 {
                let unit = durations::UNITS.into_iter().find(|unit| *unit == name)?;
                return Some(Expression::Duration(unit, argument(&mut arguments)?));
            }
            if ["std::mem", "core::mem", "mem"].contains(&pointer)
                && matches!(name.as_str(), "take" | "replace")
            {
                // An array keeps its length, which a list here does not say.
                if self.is_shadowed(qualifier)
                    || name == "take" && self.context.may_hold_an_array(&self.function)
                {
                    return None;
                }
                let mut arguments = arguments.into_iter();
                let Expression::Lent(place) = arguments.next()? else {
                    return None;
                };
                return Some(Expression::Change(place, name, arguments.collect()));
            }
            if ["std::cmp", "core::cmp", "cmp"].contains(&pointer)
                && matches!(name.as_str(), "max" | "min")
            {
                if self.is_shadowed(qualifier) {
                    return None;
                }
                let other = arguments.pop()?;
                let receiver = argument(&mut arguments)?;
                return Some(Expression::Method(
                    name,
                    receiver,
                    vec![other],
                    Vec::new(),
                    None,
                ));
            }
            let borrowed = pointer == "Cow" && matches!(name.as_str(), "Borrowed" | "Owned");
            if borrowed || name == "new" && ["Box", "Rc", "Arc"].contains(&pointer) {
                return Some(*argument(&mut arguments)?);
            }
            // `Vec::from([1, 2])`.
            if name == "from"
                && qualifier == "Vec"
                && matches!(arguments.as_slice(), [Expression::Array(_)])
            {
                return arguments.pop();
            }
            if arguments.is_empty() && name == "new" {
                match qualifier.as_str() {
                    // `Vec::<String>::new()`.
                    _ if qualifier.starts_with("Vec::<") => {
                        return Some(Expression::Array(Vec::new()));
                    }
                    "Vec" => return Some(Expression::Array(Vec::new())),
                    "String" => return Some(Expression::Constant(Data::Text(String::new()))),
                    _ => {}
                }
            }
        }
        if qualifier.is_none() {
            // `Some(out)` would hold a `&mut`.
            if lends && !starts_lower(&name) {
                return None;
            }
            if let Some(variant) = prelude_variant(&name) {
                let payload = arguments.pop()?;
                return arguments
                    .is_empty()
                    .then(|| Expression::Variant(variant, Some(Box::new(payload))));
            }
            if let Some(declaration) = self.context.record(&self.record_name(&path)?) {
                return self.by_position(&declaration, arguments);
            }
        }
        let found = match self.place_of(qualifier.as_deref(), &name, depth) {
            None if self.in_test => self.place_beside_a_test(&path, &name, depth),
            found => found,
        };
        let place = match found {
            Some(place) => place,
            None if name == "default" && arguments.is_empty() => {
                let ty = holder(qualifier.as_deref()?, self.self_type)?;
                let declared = self.context.members(&name);
                if declared.iter().any(|member| member.ty == ty)
                    || self.context.names().is_elsewhere(ty, &name)
                {
                    return None;
                }
                let ty = type_of_the_file(ty, self.context);
                let value = default_value(&ty, self.context)?;
                return Some(Expression::Constant(value));
            }
            None => return None,
        };
        Some(Expression::Call(place, arguments))
    }

    /// `drop(value)`, `black_box(value)` and `catch_unwind(|| value)`. A panic
    /// ends the reading, so the last one is `Ok`.
    fn kept_from_view(
        &mut self,
        path: &ast::Path,
        call: &ast::CallExpr,
        depth: usize,
    ) -> Option<Expression> {
        if let Some(name) = path.as_single_name_ref()
            && bound_names(&self.function)
                .1
                .iter()
                .any(|bound| bound == name.text())
        {
            return None;
        }
        let meant = of_the_library(path, &self.function)?;
        let mut arguments = call.arg_list()?.args();
        let (argument, None) = (arguments.next()?, arguments.next()) else {
            return None;
        };
        match meant.as_str() {
            "mem::drop" if !self.context.has_a_function("drop") => Some(Expression::Dropped(vec![
                self.expression(&argument, depth)?,
            ])),
            "hint::black_box" => self.expression(&argument, depth),
            "panic::catch_unwind" => {
                let run = match &argument {
                    ast::Expr::CallExpr(wrapped) => {
                        let ast::Expr::PathExpr(wrapper) = wrapped.expr()? else {
                            return None;
                        };
                        let wrapper = of_the_library(&wrapper.path()?, &self.function)?;
                        (wrapper == "panic::AssertUnwindSafe")
                            .then(|| wrapped.arg_list()?.args().next())??
                    }
                    _ => argument,
                };
                let ast::Expr::ClosureExpr(run) = run else {
                    return None;
                };
                let closure = self.closure(&run, depth)?;
                // A `return` in it leaves the closure, not the test.
                run.param_list()?.params().next().is_none().then(|| {
                    let run = Expression::Apply(Rc::new(closure), Vec::new());
                    Expression::Variant("Ok", Some(Box::new(run)))
                })
            }
            _ => None,
        }
    }

    /// The place of `crate::m::f`, or of `Row::f` for an associated function.
    fn place_of(&mut self, qualifier: Option<&str>, name: &str, depth: usize) -> Option<usize> {
        if qualifier.is_none()
            && let Some((inner, place)) = self.inner.clone()
            && inner.name().is_some_and(|inner| inner.text() == name)
        {
            if place.is_some() {
                return place;
            }
            // No path of the file is spelled like this.
            let key = format!("fn {name} {}", self.library.names.len());
            let (context, library) = (self.context, &mut *self.library);
            let place = read_function_as(key, &inner, (None, None), context, library, depth);
            self.inner = Some((inner, place));
            return place;
        }
        let holder = match qualifier {
            Some(path) => Some(holder(path, self.self_type)?),
            None => None,
        };
        let of_the_owner = match self.context.self_type() {
            Some(ty) => holder == Some(ty),
            None => holder.is_none_or(starts_lower),
        };
        if holder.is_some_and(|ty| self.context.names().is_foreign(ty)) {
            return None;
        }
        if name == self.context.owner() && of_the_owner {
            return Some(0);
        }
        if let Some(ty) = holder {
            let function = self.context.associated(ty, name)?;
            return self.member(ty, &function, depth);
        }
        if self.in_test {
            return None;
        }
        match self.library.names.iter().position(|known| known == name) {
            Some(place) => Some(place),
            None => {
                let function = self.context.function(name)?;
                read_function(&function, None, self.context, self.library, depth)
            }
        }
    }

    /// The place of the plain function that `path` means in a test: one
    /// declared beside the test, or one of the owner's module.
    fn place_beside_a_test(&mut self, path: &ast::Path, name: &str, depth: usize) -> Option<usize> {
        let imports = self.imports?;
        let node = self.node_of(path);
        if path.qualifier().is_none() {
            let (_, bound) = bound_names(&self.function);
            if bound.iter().any(|bound| bound == name) || imported_in_a_block(&node, name) {
                return None;
            }
            // The diff may have changed one of the owner's module.
            if !imports.of_the_owners_module(path, &node)
                && let Some(function) = locals::function_beside(&self.function, name)?
            {
                // No path of the file is spelled like this.
                let key = format!("beside {name}");
                if let Some(place) = self.library.names.iter().position(|known| *known == key) {
                    return Some(place);
                }
                let readable = self.library.names.len() < MAX_FUNCTIONS
                    && locals::is_plain(&function)
                    && only_lifetimes(function.generic_param_list())
                    // Only what the owner returns to the test itself is kept.
                    && !locals::names(function.syntax(), self.context.owner());
                let (context, library) = (self.context, &mut *self.library);
                return readable
                    .then(|| {
                        let within = (None, self.imports);
                        read_function_as(key, &function, within, context, library, depth)
                    })
                    .flatten();
            }
        }
        let function = imports.function(path, &node)?;
        // An import may give the function another name.
        let name = function.name()?.text().to_string();
        if name == self.context.owner() {
            return self.context.self_type().is_none().then_some(0);
        }
        let known = self.library.names.iter().position(|known| *known == name);
        match known {
            Some(place) => Some(place),
            None => read_function(&function, None, self.context, self.library, depth),
        }
    }

    /// The type that `call` takes from where its value goes.
    fn wanted(&self, call: &ast::MethodCallExpr) -> Option<ast::Type> {
        wanted_type(call, |field| {
            let record = field.syntax().ancestors().find_map(ast::RecordExpr::cast)?;
            let name = field.field_name()?;
            let name = name.text().trim_start_matches("r#").to_string();
            let declaration = self.declaration(&record.path()?)?;
            let mut fields = declaration.fields().iter();
            fields
                .find(|(held, _)| *held == name)
                .map(|(_, ty)| ty.clone())
        })
    }

    /// `ToString::to_string`, `Some` or the name of a function as the closure
    /// that calls it with the `taken` parts it is given.
    fn named_closure(
        &mut self,
        named: &ast::PathExpr,
        taken: usize,
        depth: usize,
    ) -> Option<Expression> {
        let path = named.path()?;
        let segment = path.segment()?;
        if let Some(name) = path.as_single_name_ref()
            && let Some(closure) = self.held(name.text())
        {
            return Some(Expression::Held(closure));
        }
        if segment.generic_arg_list().is_some() {
            return None;
        }
        let name = segment.name_ref()?.text().to_string();
        let qualifier = path.qualifier();
        let qualifier = qualifier.map(|qualifier| qualifier.syntax().text().to_string());
        // No name of a source starts with a digit.
        let names = (0..taken).map(|at| at.to_string()).collect::<Vec<_>>();
        let mut parts = names.iter().cloned().map(Expression::Local);
        let of_the_library = qualifier.as_deref().is_some_and(|holder| {
            LIBRARY_HOLDERS.contains(&holder) || IntType::named(holder).is_some()
        });
        let body = if of_the_library {
            let mut receiver = Box::new(parts.next()?);
            // `i32::max` says the type that a literal it is given has.
            if let Some(ty) = qualifier.as_deref().and_then(IntType::named) {
                receiver = Box::new(Expression::Typed(Type::Int(ty), receiver));
            }
            match name.as_str() {
                _ if !self.context.leaves_to_the_library(&name) => return None,
                "from" if qualifier.as_deref() == Some("String") => {
                    Expression::Typed(Type::Text, receiver)
                }
                _ => Expression::Method(name, receiver, parts.collect(), Vec::new(), None),
            }
        } else if let (None, Some(variant)) = (&qualifier, prelude_variant(&name)) {
            Expression::Variant(variant, Some(Box::new(parts.next()?)))
        } else {
            let place = self.place_of(qualifier.as_deref(), &name, depth)?;
            Expression::Call(place, parts.collect())
        };
        let parameters = names.into_iter();
        let parameters = parameters.map(|name| (Pattern::Name(name), Type::Other));
        Some(Expression::Closure(parameters.collect(), Box::new(body)))
    }

    fn method(&mut self, call: &ast::MethodCallExpr, depth: usize) -> Option<Expression> {
        let name = call.name_ref()?.text().to_string();
        // `collect::<Vec<_>>()` and `sum::<u32>()`.
        let spelled = match call.generic_arg_list() {
            Some(arguments) => {
                let mut arguments = arguments.generic_args();
                match (arguments.next()?, arguments.next()) {
                    (ast::GenericArg::TypeArg(ty), None) => Some(self.declared(&ty.ty()?)?),
                    _ => return None,
                }
            }
            None => None,
        };
        if spelled.is_some() && !matches!(name.as_str(), "collect" | "sum" | "product" | "parse") {
            return None;
        }
        // One of a type or trait of the file is read below.
        // Of an `Option`; an iterator is told how many to take.
        let emptied = name == "take" && call.arg_list()?.args().next().is_none();
        if (emptied || lists::changes(&name)) && self.context.leaves_to_the_library(&name) {
            match self.place(call.receiver()?, depth) {
                Some(place) => {
                    let arguments = self.arguments(&name, call, depth)?;
                    return Some(Expression::Change(place, name, arguments));
                }
                // Of an `Ordering`, which it leaves as it is.
                None if name == "reverse" => {}
                None => return None,
            }
        }
        let receiver = self.receiver(&call.receiver()?, depth)?;
        if lists::advances(&name) && !matches!(receiver, Expression::Method(..)) {
            return None;
        }
        let mut arguments = self.arguments(&name, call, depth)?;
        let total = match name.as_str() {
            "sum" => Some(ArithOp::Add),
            "product" => Some(ArithOp::Mul),
            _ => None,
        };
        if let Some(op) = total
            && arguments.is_empty()
            && self.context.leaves_to_the_library(&name)
        {
            let ty = spelled.unwrap_or(Type::Other);
            return Some(Expression::Total(op, ty, Box::new(receiver)));
        }
        let of_the_library = arguments.is_empty() && self.context.leaves_to_the_library(&name);
        if name == "parse" && of_the_library {
            let ty = match spelled {
                Some(ty) => ty,
                None => self.declared(&self.wanted(call)?)?,
            };
            return Some(Expression::Parse(ty, Box::new(receiver)));
        }
        if name == "try_into" && of_the_library {
            let Type::Int(ty) = self.declared(&self.wanted(call)?)? else {
                return None;
            };
            return Some(Expression::Fit(ty, Box::new(receiver)));
        }
        if name == "into" && of_the_library {
            let wanted = self.wanted(call)?;
            if is_any_error(&wanted) {
                return Some(receiver);
            }
            let ty = self.declared(&wanted)?;
            let receiver = Box::new(receiver);
            return Some(match ty {
                Type::Int(_) | Type::Float(_) | Type::Char => Expression::Convert(ty, receiver),
                // A `String` from a `&str` or itself.
                Type::Text => Expression::Typed(ty, receiver),
                _ => return None,
            });
        }
        if name == "unwrap_or_default"
            && of_the_library
            && let Some(empty) = match &receiver {
                Expression::Parse(ty, _) => default_value(ty, self.context),
                _ => (self.wanted(call))
                    .and_then(|wanted| self.declared(&wanted))
                    .and_then(|ty| default_value(&ty, self.context)),
            }
        {
            arguments.push(Expression::Constant(empty));
            let name = "unwrap_or".to_string();
            return Some(Expression::Method(
                name,
                Box::new(receiver),
                arguments,
                Vec::new(),
                None,
            ));
        }
        let places = self.places(&name, depth);
        let place = self.place(call.receiver()?, depth);
        let called = Expression::Method(name, Box::new(receiver), arguments, places, place);
        Some(match spelled {
            Some(ty) => Expression::Typed(ty, Box::new(called)),
            None => called,
        })
    }

    /// What the method is called with. The last argument may be a closure.
    fn arguments(
        &mut self,
        name: &str,
        call: &ast::MethodCallExpr,
        depth: usize,
    ) -> Option<Vec<Expression>> {
        let mut arguments = Vec::new();
        let mut given = call.arg_list()?.args().peekable();
        while let Some(argument) = given.next() {
            let mut taken = closures::taken(name).filter(|_| given.peek().is_none());
            // `text.split(char::is_whitespace)`.
            if matches!(&argument, ast::Expr::PathExpr(named) if of_a_character(named)) {
                taken = Some(1);
            }
            arguments.push(match (&argument, taken) {
                (ast::Expr::ClosureExpr(closure), _) => self.closure(closure, depth)?,
                (ast::Expr::PathExpr(named), Some(taken)) => {
                    self.named_closure(named, taken, depth)?
                }
                (other, _) => self.argument(other, depth)?,
            });
        }
        Some(arguments)
    }

    /// Whether the first name of `path` means something else than the module of
    /// the standard library.
    fn is_shadowed(&self, path: &str) -> bool {
        let first = path.split("::").next().unwrap_or(path);
        let file = self.function.ancestors().last();
        file.is_some_and(|file| means_another(&file, first)) || self.context.means_another(first)
    }

    /// The places of the functions called `name`, by the type of the file that
    /// has them. An empty type stands for all others.
    fn places(&mut self, name: &str, depth: usize) -> Vec<(String, Option<usize>)> {
        // The first entry of a type is the one that counts.
        let names = self.context.names();
        let mut places: Vec<_> = names
            .holders(name)
            .map(|ty| (ty.to_string(), None))
            .collect();
        if names.is_hidden(name) {
            places.push((String::new(), None));
        }
        for member in self.context.members(name) {
            let owners = name == self.context.owner()
                && self.context.self_type() == Some(member.ty.as_str());
            let place = if owners {
                member.alone.then_some(0)
            } else {
                member
                    .function
                    .and_then(|function| self.member(&member.ty, &function, depth))
            };
            let of_a_record = self.context.has_type(&member.ty);
            places.push((member.ty.clone(), place));
            if !of_a_record {
                // `impl Trait for str`, under no name of a record.
                places.push((String::new(), None));
            }
        }
        places
    }

    /// An argument, which may lend a place to the function.
    fn argument(&mut self, argument: &ast::Expr, depth: usize) -> Option<Expression> {
        let lent = match argument {
            ast::Expr::RefExpr(lent) if lent.mut_token().is_some() => lent.expr()?,
            // A `&mut` parameter goes on to the next function.
            ast::Expr::PathExpr(path) => {
                let name = path.path()?.as_single_name_ref();
                if !name.is_some_and(|name| self.lent.contains(&name.text().to_string())) {
                    return self.expression(argument, depth);
                }
                argument.clone()
            }
            _ => return self.expression(argument, depth),
        };
        Some(Expression::Lent(self.place(lent, depth)?))
    }

    /// What a method is called on: a value, or the iterator `(start..end)`.
    fn receiver(&mut self, receiver: &ast::Expr, depth: usize) -> Option<Expression> {
        if let ast::Expr::ParenExpr(inner) = receiver
            && let Some(range @ ast::Expr::RangeExpr(_)) = inner.expr()
        {
            return Some(*self.iterable(&range, depth)?);
        }
        self.expression(receiver, depth)
    }

    fn closure(&mut self, closure: &ast::ClosureExpr, depth: usize) -> Option<Expression> {
        if closure.async_token().is_some()
            || closure.gen_token().is_some()
            || closure.static_token().is_some()
            || closure.for_binder().is_some()
            || has_attribute(closure.syntax())
        {
            return None;
        }
        let mut parameters = Vec::new();
        for parameter in closure.param_list()?.params() {
            let ty = match parameter.ty() {
                Some(ty) => self.declared(&ty)?,
                None => Type::Other,
            };
            parameters.push((self.pattern(&parameter.pat()?)?, ty));
        }
        let outer = std::mem::replace(&mut self.in_closure, true);
        let body = self.expression(&closure.body()?, depth);
        self.in_closure = outer;
        Some(Expression::Closure(parameters, Box::new(body?)))
    }

    /// The place of `function`, an associated one of `ty`. One that is not
    /// read leaves nothing behind.
    fn member(&mut self, ty: &str, function: &ast::Fn, depth: usize) -> Option<usize> {
        let name = format!("{ty}::{}", function.name()?.text());
        if let Some(place) = self.library.names.iter().position(|known| *known == name) {
            return Some(place);
        }
        if !self.context.has_type(ty) {
            return None;
        }
        let known = self.library.names.len();
        let place = read_function(function, Some(ty), self.context, self.library, depth);
        if place.is_none() {
            self.library.names.truncate(known);
            self.library.functions.truncate(known);
        }
        place
    }

    /// `vec![..]`, and in a test the assertions. An assertion's message is
    /// evaluated only when it fails, which ends the reading.
    fn invocation(&mut self, invoked: &ast::MacroCall, depth: usize) -> Option<Expression> {
        let outermost = self.invocation.is_none();
        if outermost {
            self.invocation = Some(invoked.syntax().clone());
        }
        let read = self.operands(invoked, depth);
        if outermost {
            self.invocation = None;
        }
        read
    }

    fn operands(&mut self, invoked: &ast::MacroCall, depth: usize) -> Option<Expression> {
        let path = invoked.path()?;
        let name = path.segment()?.name_ref()?.text().to_string();
        let of_a_log = LOG_MACROS.contains(&name.as_str());
        if let Some(holder) = path.qualifier() {
            let holder = holder.syntax().text().to_string();
            let known =
                holder == "std" || of_a_log && ["log", "tracing"].contains(&holder.as_str());
            if !known {
                return None;
            }
        } else if self.context.defines_macro(&name) {
            return None;
        }
        if PANIC_MACROS.contains(&name.as_str()) {
            return Some(Expression::Panic);
        }
        let (texts, repeated) = operand_texts(invoked)?;
        if name == "matches" {
            let [value, pattern] = texts.as_slice() else {
                return None;
            };
            return self.matched((value, pattern), depth);
        }
        let operands = texts.iter().map(|text| parse_clean_expression(text.trim()));
        let mut operands = operands.collect::<Option<Vec<_>>>()?.into_iter();
        if name == "vec" && repeated {
            let (part, count) = (operands.next(), operands.next());
            return Some(Expression::Repeat(
                self.boxed(part, depth)?,
                self.boxed(count, depth)?,
            ));
        }
        if name == "vec" {
            return Some(Expression::Array(self.all(operands, depth)?));
        }
        if repeated {
            return None;
        }
        if of_a_log || PRINT_MACROS.contains(&name.as_str()) {
            // The first one is the text that says how to write the others.
            if operands.len() > 0 && !matches!(operands.next(), Some(ast::Expr::Literal(_))) {
                return None;
            }
            return Some(Expression::Dropped(self.all(operands, depth)?));
        }
        if name == "format" {
            return self.written(operands, depth);
        }
        let first = self.boxed(operands.next(), depth)?;
        let negated = match name.as_str() {
            "assert" | "debug_assert" => return Some(Expression::Assert(first)),
            "assert_eq" | "debug_assert_eq" => false,
            "assert_ne" | "debug_assert_ne" => true,
            _ => return None,
        };
        let second = self.boxed(operands.next(), depth)?;
        let compared = Expression::Compare(CmpOp::Eq { negated }, first, second);
        Some(Expression::Assert(Box::new(compared)))
    }

    /// `format!("{a}-{}-{c}", b, c = 1)`. An operand with a name of its own
    /// parses as an assignment.
    fn written(
        &mut self,
        operands: impl Iterator<Item = ast::Expr>,
        depth: usize,
    ) -> Option<Expression> {
        // `x = value` names an operand; no operand is an assignment.
        let mut named: Vec<(String, ast::Expr)> = Vec::new();
        let mut given = Vec::new();
        for operand in operands {
            match &operand {
                ast::Expr::BinExpr(assigned)
                    if matches!(
                        assigned.op_kind(),
                        Some(ast::BinaryOp::Assignment { op: None })
                    ) =>
                {
                    named.push((assigned.lhs()?.syntax().text().to_string(), assigned.rhs()?));
                }
                _ if named.is_empty() => given.push(operand),
                _ => return None,
            }
        }
        if given.is_empty() {
            return None;
        }
        let ast::Expr::Literal(format) = given.remove(0) else {
            return None;
        };
        let Data::Text(format) = constant(&format)? else {
            return None;
        };
        let (parts, names) = written::parts(&format, given.len())?;
        let mut values = self.all(given.into_iter(), depth)?;
        for name in names {
            let held = named.iter().find(|(held, _)| *held == name);
            values.push(match held {
                Some((_, operand)) => self.expression(operand, depth)?,
                None => self.expression(&parse_clean_expression(&name)?, depth)?,
            });
        }
        Some(Expression::Written(parts, values))
    }

    /// `matches!(value, pattern if guard)`, as the `match` it stands for.
    fn matched(&mut self, (value, pattern): (&str, &str), depth: usize) -> Option<Expression> {
        let text = format!("match {{ {value} }} {{ {pattern} => true, _ => false }}");
        let parsed = parse_clean_expression(&text)?;
        let ast::Expr::MatchExpr(matched) = &parsed else {
            return None;
        };
        // A pattern that ends the arm early would add another.
        if matched.match_arm_list()?.arms().count() != 2 {
            return None;
        }
        self.expression(&parsed, depth)
    }

    fn pattern(&self, pattern: &ast::Pat) -> Option<Pattern> {
        Some(match pattern {
            ast::Pat::WildcardPat(_) => Pattern::Any,
            ast::Pat::ParenPat(inner) => self.pattern(&inner.pat()?)?,
            ast::Pat::RefPat(inner) if inner.mut_token().is_none() => {
                self.pattern(&inner.pat()?)?
            }
            ast::Pat::IdentPat(ident) if ident.pat().is_none() && ident.ref_token().is_none() => {
                let name = ident.name()?.text().to_string();
                if name == "None" {
                    Pattern::Variant("None", None)
                } else {
                    // Any other capital could be a constant.
                    starts_lower(&name).then_some(Pattern::Name(name))?
                }
            }
            ast::Pat::LiteralPat(literal) => match literal_pattern(literal)? {
                Data::Int(value, _) => Pattern::Range(value, value),
                other => Pattern::Exactly(other),
            },
            ast::Pat::RangePat(range) => {
                use ra_ap_syntax::ast::RangeItem;
                let bound = |pattern: ast::Pat| match pattern {
                    ast::Pat::LiteralPat(literal) => match literal_pattern(&literal)? {
                        Data::Int(value, _) => Some(value),
                        Data::Char(character) => Some(i128::from(u32::from(character))),
                        _ => None,
                    },
                    _ => None,
                };
                let low = match range.start() {
                    Some(start) => bound(start)?,
                    None => i128::MIN,
                };
                let high = match (range.end(), range.op_kind()?) {
                    (Some(end), ast::RangeOp::Inclusive) => bound(end)?,
                    (Some(end), ast::RangeOp::Exclusive) => bound(end)?.checked_sub(1)?,
                    (None, _) => i128::MAX,
                };
                Pattern::Range(low, high)
            }
            ast::Pat::OrPat(alternatives) => Pattern::Either(self.patterns(alternatives.pats())?),
            ast::Pat::TuplePat(tuple) => Pattern::Tuple(self.patterns(tuple.fields())?),
            ast::Pat::PathPat(path) => {
                let path = path.path()?;
                let name = path.segment()?.name_ref()?.text().to_string();
                let holder = path.qualifier()?.syntax().text().to_string();
                if let Some(variant) = ordering_variant(&holder, &name) {
                    return Some(Pattern::Variant(variant, None));
                }
                let variant = self.variant(&path)?;
                (variant.fields().is_empty())
                    .then(|| Pattern::Record(variant.shape().name.clone(), Vec::new()))?
            }
            ast::Pat::TupleStructPat(parts) => {
                let path = parts.path()?;
                let mut listed: Vec<ast::Pat> = parts.fields().collect();
                // `Kind::Variant(first, ..)`.
                if matches!(listed.last(), Some(ast::Pat::RestPat(_))) {
                    listed.pop();
                }
                let mut fields = self.patterns(listed.into_iter())?;
                if let Some(variant) = self.variant(&path) {
                    let fields = fields.into_iter().enumerate();
                    let fields = fields.map(|(at, part)| (at.to_string(), part)).collect();
                    return Some(Pattern::Record(variant.shape().name.clone(), fields));
                }
                let name = self.record_name(&path)?;
                if let Some(variant) = prelude_variant(&name) {
                    let payload = fields.pop()?;
                    fields
                        .is_empty()
                        .then(|| Pattern::Variant(variant, Some(Box::new(payload))))?
                } else {
                    self.context.record(&name)?;
                    let fields = fields.into_iter().enumerate();
                    let fields = fields.map(|(at, part)| (at.to_string(), part)).collect();
                    Pattern::Record(name, fields)
                }
            }
            ast::Pat::RecordPat(record) => {
                let name = self.declaration(&record.path()?)?.shape().name.clone();
                let mut fields = Vec::new();
                for field in record.record_pat_field_list()?.fields() {
                    let pattern = field.pat()?;
                    let name = match field.name_ref() {
                        Some(name) => field_name(&name),
                        // `Row { total }` binds the field's own name.
                        None => match &pattern {
                            ast::Pat::IdentPat(ident) => ident.name()?.text().to_string(),
                            _ => return None,
                        },
                    };
                    if has_attribute(field.syntax()) {
                        return None;
                    }
                    fields.push((name, self.pattern(&pattern)?));
                }
                Pattern::Record(name, fields)
            }
            _ => return None,
        })
    }

    fn patterns(&self, patterns: impl Iterator<Item = ast::Pat>) -> Option<Vec<Pattern>> {
        patterns.map(|pattern| self.pattern(&pattern)).collect()
    }
}

/// Whether evaluating an index twice does what evaluating it once does.
fn is_calm(index: &Expression) -> bool {
    match index {
        Expression::Constant(_) | Expression::Local(_) => true,
        Expression::Typed(_, inner)
        | Expression::Cast(_, inner)
        | Expression::Convert(_, inner)
        | Expression::Negate(inner)
        | Expression::Part(inner, Step::Field(_)) => is_calm(inner),
        Expression::Part(whole, Step::Index(at)) => is_calm(whole) && is_calm(at),
        Expression::Arithmetic(_, left, right) => is_calm(left) && is_calm(right),
        // One of the standard library, which changes nothing.
        Expression::Method(_, receiver, arguments, places, _) => {
            places.is_empty() && is_calm(receiver) && arguments.iter().all(is_calm)
        }
        _ => false,
    }
}

/// An attribute may remove what it stands on (`#[cfg(..)]`).
fn has_attribute(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.children()
        .any(|child| ast::Attr::can_cast(child.kind()))
}

/// Whether a `use` in a test brings in names one by one, always.
fn imports_plain_names(item: &ast::Use) -> bool {
    !has_attribute(item.syntax())
        && item
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .all(|tree| tree.star_token().is_none())
}

pub(super) fn starts_lower(name: &str) -> bool {
    name.trim_start_matches("r#")
        .starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
}

fn field_name(name: &ast::NameRef) -> String {
    let text = name.syntax().text().to_string();
    text.trim_start_matches("r#").to_string()
}

fn literal_pattern(literal: &ast::LiteralPat) -> Option<Data> {
    match (
        literal.minus_token().is_some(),
        constant(&literal.literal()?)?,
    ) {
        (true, Data::Int(value, ty)) => Some(Data::Int(value.checked_neg()?, ty)),
        (true, Data::Float(value, ty)) => Some(Data::Float(-value, ty)),
        (true, _) => None,
        (false, value) => Some(value),
    }
}

pub(super) fn constant(literal: &ast::Literal) -> Option<Data> {
    match literal.kind() {
        ast::LiteralKind::Bool(value) => Some(Data::Bool(value)),
        ast::LiteralKind::String(text) => Some(Data::Text(text.value().ok()?.into_owned())),
        ast::LiteralKind::Char(character) => Some(Data::Char(character.value().ok()?)),
        ast::LiteralKind::Byte(byte) => {
            let byte = i128::from(byte.value().ok()?);
            Some(Data::Int(byte, IntType::named("u8")))
        }
        ast::LiteralKind::FloatNumber(number) => {
            let ty = match number.suffix() {
                Some(suffix) => Some(FloatType::named(suffix)?),
                None => None,
            };
            decimals::held(decimals::spelled(&number)?, None, ty)
        }
        ast::LiteralKind::IntNumber(number) => {
            // `2f64`.
            if let Some(ty) = number.suffix().and_then(FloatType::named) {
                let value = i32::try_from(number.value().ok()?).ok()?;
                return Some(decimals::literal(f64::from(value), Some(ty)));
            }
            let value = i128::try_from(number.value().ok()?).ok()?;
            let ty = match number.suffix() {
                Some(suffix) => Some(IntType::named(suffix)?),
                None => None,
            };
            // `-128i8` spells 128, one past the type.
            ty.is_none_or(|ty| value <= ty.high.saturating_add(1))
                .then_some(Data::Int(value, ty))
        }
        _ => None,
    }
}

/// The texts between the top-level commas of a macro's arguments, or the two
/// around the semicolon of `vec![0; n]`, which the answer tells.
fn operand_texts(invoked: &ast::MacroCall) -> Option<(Vec<String>, bool)> {
    let tree = invoked.token_tree()?;
    let mut texts = vec![String::new()];
    let mut separators = Vec::new();
    for part in tree.syntax().children_with_tokens() {
        match part.kind() {
            separator @ (SyntaxKind::COMMA | SyntaxKind::SEMICOLON) => {
                separators.push(separator);
                texts.push(String::new());
            }
            _ => texts.last_mut()?.push_str(&part.to_string()),
        }
    }
    // The delimiters are the first and the last token of the tree.
    let first = texts.first_mut()?;
    *first = first.strip_prefix(['(', '[', '{'])?.to_string();
    let last = texts.last_mut()?;
    *last = last.strip_suffix([')', ']', '}'])?.to_string();
    // A trailing comma ends the list, and an empty list has no operand.
    if texts.last()?.trim().is_empty() {
        texts.pop();
    }
    let repeated = separators == [SyntaxKind::SEMICOLON];
    if !repeated && separators.contains(&SyntaxKind::SEMICOLON) {
        return None;
    }
    Some((texts, repeated))
}
