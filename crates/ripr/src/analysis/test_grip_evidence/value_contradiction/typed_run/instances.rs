//! A function with type or const parameters, spelled with types (#21790).
//!
//! `fn f<T: PartialOrd>(a: T, b: T) -> T` is run as `fn f(a: i32, b: i32) ->
//! i32`. A test that calls it with values of another type gives no answer for
//! that spelling, so each of a few types is tried.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxToken, TextRange,
    ast::{self, HasGenericParams, HasName, HasTypeBounds},
};

/// The types to try, that of a plain integer literal first.
const TYPES: [&str; 9] = [
    "i32", "String", "f64", "f32", "char", "u8", "u32", "u64", "usize",
];

/// The two versions of an owner, each time with other types for its type
/// parameters; the versions themselves where the owner has none.
pub(super) fn of_versions([current, baseline]: [&str; 2]) -> Vec<[String; 2]> {
    let as_written = || vec![[current.to_string(), baseline.to_string()]];
    let Some(parameters) = parameters(current) else {
        return as_written();
    };
    if parameters.is_empty() {
        return as_written();
    }
    let types: &[&str] = if parameters
        .iter()
        .any(|found| matches!(found, Parameter::Type(_)))
    {
        &TYPES
    } else {
        // Without a type to choose there is one spelling.
        &TYPES[..1]
    };
    let spelled = types.iter().filter_map(|ty| {
        Some([
            with_types(current, &parameters, ty)?,
            with_types(baseline, &parameters, ty)?,
        ])
    });
    spelled.collect()
}

enum Parameter {
    /// A type parameter, or an `impl` type in the place of one.
    Type(String),
    /// A type that every caller passes a text for, as `S: AsRef<str>`.
    Text(String),
    /// `const N: usize`, the length of this parameter.
    Length(String, String),
}

fn function(text: &str) -> Option<ast::Fn> {
    let parse = parse_clean_source_file(text)?;
    parse.tree().syntax().children().find_map(ast::Fn::cast)
}

/// What stands for a type or a length in the function. `None` for a parameter
/// that is not read, such as a closure's type.
fn parameters(text: &str) -> Option<Vec<Parameter>> {
    let function = function(text)?;
    let Some(list) = function.generic_param_list() else {
        return Some(Vec::new());
    };
    let mut found = Vec::new();
    for parameter in list.generic_params() {
        found.push(match parameter {
            ast::GenericParam::LifetimeParam(_) => continue,
            ast::GenericParam::TypeParam(parameter) => {
                let name = parameter.name()?.text().to_string();
                let bounds = bounds_of(&function, &parameter, &name);
                if bounds.iter().any(|bound| bound.starts_with("Fn")) {
                    return None;
                }
                let text = ["AsRef<str>", "Into<String>", "Borrow<str>"];
                if bounds.iter().any(|bound| text.contains(&bound.as_str())) {
                    Parameter::Text(name)
                } else {
                    Parameter::Type(name)
                }
            }
            ast::GenericParam::ConstParam(parameter) => {
                let name = parameter.name()?.text().to_string();
                let measured = measured(&function, &name)?;
                Parameter::Length(name, measured)
            }
        });
    }
    Some(found)
}

fn bounds_of(function: &ast::Fn, parameter: &ast::TypeParam, name: &str) -> Vec<String> {
    let clauses = function.where_clause().into_iter();
    let clauses = clauses
        .flat_map(|clause| clause.predicates())
        .filter(|clause| {
            clause
                .ty()
                .is_some_and(|ty| ty.syntax().text().to_string().trim() == name)
        });
    let lists = clauses.map(|clause| clause.type_bound_list());
    let lists = lists.chain([parameter.type_bound_list()]).flatten();
    lists
        .flat_map(|list| list.bounds())
        .map(|bound| {
            let text = bound.syntax().text().to_string();
            text.split_whitespace().collect()
        })
        .collect()
}

/// The parameter whose type is `[_; name]`, bound under a name that nothing
/// else in the function has.
fn measured(function: &ast::Fn, name: &str) -> Option<String> {
    let parameters = function.param_list()?;
    let found = parameters.params().find_map(|parameter| {
        let ty = match parameter.ty()? {
            ast::Type::RefType(reference) => reference.ty()?,
            ty => ty,
        };
        let ast::Type::ArrayType(array) = ty else {
            return None;
        };
        let length = array.const_arg()?.expr()?;
        let ast::Pat::IdentPat(bound) = parameter.pat()? else {
            return None;
        };
        (length.syntax().text() == name)
            .then(|| bound.name())
            .flatten()
            .map(|bound| bound.text().to_string())
    })?;
    let bindings = function.syntax().descendants();
    let bindings = bindings.filter_map(ast::IdentPat::cast);
    let named = bindings.filter(|bound| bound.name().is_some_and(|bound| bound.text() == found));
    (named.count() == 1).then_some(found)
}

/// `text` with `ty` for each type parameter and a list for each array whose
/// length is a parameter.
fn with_types(text: &str, parameters: &[Parameter], ty: &str) -> Option<String> {
    let function = function(text)?;
    let mut edits: Vec<(TextRange, String)> = Vec::new();
    let removed = [
        function
            .generic_param_list()
            .map(|list| list.syntax().text_range()),
        function
            .where_clause()
            .map(|clause| clause.syntax().text_range()),
    ];
    edits.extend(
        removed
            .into_iter()
            .flatten()
            .map(|range| (range, String::new())),
    );
    let is_length = |found: &str| {
        let mut parameters = parameters.iter();
        parameters.any(|parameter| matches!(parameter, Parameter::Length(name, _) if name == found))
    };
    for array in function
        .syntax()
        .descendants()
        .filter_map(ast::ArrayType::cast)
    {
        let Some(length) = array.const_arg().and_then(|length| length.expr()) else {
            continue;
        };
        if is_length(&length.syntax().text().to_string()) {
            // `[T; N]` becomes `Vec<T>`; the type inside keeps its own edits.
            let part = array.ty()?.syntax().text_range();
            let whole = array.syntax().text_range();
            edits.push((
                TextRange::new(whole.start(), part.start()),
                "Vec<".to_string(),
            ));
            edits.push((TextRange::new(part.end(), whole.end()), ">".to_string()));
        }
    }
    let inside_an_edit = |token: &SyntaxToken, edits: &[(TextRange, String)]| {
        edits
            .iter()
            .any(|(range, _)| range.contains_range(token.text_range()))
    };
    let removals = edits.clone();
    let tokens = function.syntax().descendants_with_tokens();
    for token in tokens.filter_map(|element| element.into_token()) {
        if token.kind() != SyntaxKind::IDENT || inside_an_edit(&token, &removals) {
            continue;
        }
        let spelled = parameters.iter().find_map(|parameter| match parameter {
            Parameter::Type(name) => (name == token.text()).then(|| ty.to_string()),
            Parameter::Text(name) => (name == token.text()).then(|| "String".to_string()),
            Parameter::Length(name, list) => {
                (name == token.text()).then(|| format!("({list}.len())"))
            }
        });
        if let Some(spelled) = spelled {
            edits.push((token.text_range(), spelled));
        }
    }
    edits.sort_by_key(|(range, _)| range.start());
    let mut made = String::new();
    let mut from = 0;
    for (range, spelled) in edits {
        let (start, end) = (usize::from(range.start()), usize::from(range.end()));
        made.push_str(text.get(from..start)?);
        made.push_str(&spelled);
        from = end;
    }
    made.push_str(text.get(from..)?);
    Some(made)
}
