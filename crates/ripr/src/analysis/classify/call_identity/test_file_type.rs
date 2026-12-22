//! Whether a test's qualified call `Type::name(..)` runs a type its own file
//! declares rather than the changed crate type (#19619).
//!
//! The reading is lexical, withhold-only and a closed positive form
//! (RIPR-SPEC-0197). Anything outside the form keeps its earlier reading.
//! It withholds the credit only when all of these hold:
//!
//! - the test fn is a plain module-level `#[test] fn name() { .. }`: its only
//!   attribute is exactly `#[test]` (doc comments aside), and it is not
//!   `async`, `unsafe`, `const` or `extern` and has no parameter, generics,
//!   return type or `where` clause;
//! - the test body, masked for comments and strings, holds nothing but
//!   assertion macros (`assert!`, `assert_eq!`, `assert_ne!`, `debug_assert*`)
//!   whose arguments hold only calls `Type::name(..)` of the owner's bare type
//!   name, literals, operators, parentheses and `!`: every identifier is an
//!   assertion macro name, the type name directly before `::name(`, `true` or
//!   `false`, and there is no `let`, `use`, nested item, block, other macro
//!   or `{` `}` in a string;
//! - the type name read at the test fn's module is a `struct`, `enum` or
//!   `union` the file declares: by a declaration in that module, an explicit
//!   `use` that reads to one, or, when the module binds the name no other way,
//!   a glob of an inline module of the file whose declaration is a plain `pub`
//!   item (or the glob's own ancestor module). An explicit binding beats a
//!   glob, and a declaration beats both. A `type` alias, a path that leaves
//!   the file, an out-of-line module, a renaming import, a second binding of
//!   the name, a glob the reader cannot read, a non-inert attribute on a
//!   binding item or module, a macro definition or item-position macro, an
//!   `include!`, a `#[path]` and more than 32 declarations or 32 `impl`
//!   blocks of the name all stand down;
//! - the file holds exactly one inherent method of the owner's name for that
//!   type (no trait impl of the type defining the name, no generic or
//!   out-of-line impl), and that method is closed: plainly `pub`, no generics, `self`
//!   receiver, `where`, attribute other than a doc comment, `async`, `unsafe`
//!   or `extern`; every parameter type and the return type is a plainly
//!   spelled built-in primitive (`bool`, `char`, `u8`..`u128`, `i8`..`i128`,
//!   `usize`, `isize`, `f32`, `f64`); and every identifier in its body is
//!   one of its parameter names or `if`, `else`, `match`, `true`, `false`,
//!   `return` (so literals, parameters, operators, parentheses, `if` and
//!   `match`; a parameter directly before `{`, as in `match q {`, stands
//!   down);
//! - the file spells no name token and no `use` path segment like a primitive
//!   or an assertion macro, imports no name `test` or like an inert attribute
//!   (`use pm::derive;` makes the attribute a proc macro), holds no inner
//!   attribute below the file root (`impl C { #![cfg(any())] .. }` removes
//!   the method) and no non-inert one at the root, and holds no `macro_use`
//!   and no `extern crate`, so the assertion macros and attributes are the
//!   standard ones;
//! - no binding on the way is read through `crate::`: the same file text can
//!   be compiled under another root (`mod x;` in another test, `#[path]`
//!   from `src/`, `include!`), where `crate::` names that root;
//! - no indexed file may compile the test file's text again or change what
//!   it means: the workspace holds no `#[path]`, no word `include`, no
//!   `macro_use`, no `macro_rules!` named like an assertion macro, no
//!   macro-built `mod $n;` or `#[$a]`, and no out-of-line `mod name;` named
//!   like the file's stem (or, for `mod.rs` and `main.rs`, its directory;
//!   case ignored), and every indexed file sits in an edition 2018+
//!   package (a 2015 file can mount the test file through an unindexed
//!   crate's macro).
//!   A mounting file brings its own macros (`macro_rules!
//!   assert` before `mod x;`), crate and edition. A file the index skips
//!   (`// @generated`, a default-ignored directory such as `fixtures/`) is
//!   not read: such a file mounting the test file is a known limit;
//! - the rival `impl` sits directly in modules (not a fn body or `const`
//!   block) whose attributes, and its own, are inert (no `cfg`);
//! - the package reads paths as edition 2018 or later (own or inherited
//!   edition, no target overriding it): edition 2015 reads `use a::C` from
//!   the crate root;
//! - the rival method is plainly `pub`: method resolution skips a method the
//!   test cannot see and picks a trait method of the name instead.
//!
//! The form checks what it names. A body that is not closed (a call, an
//! operator on a crate type, a `Drop`, a `Deref`, a const or static read), a
//! test that reaches the crate by another route (a helper, a fn item used as
//! a value, another crate fn) stand down and keep the earlier reading. A
//! glob of another crate that brings in a type named like a primitive is not
//! detected; the test's literal arguments still reach the test-file method.
//! Why a withheld test cannot rank above its earlier reading: the form leaves
//! the test no nested fn, closure, attribute or other wrapper, only top-level
//! assertions that the earlier reading credited by a direct owner call, so the
//! name-only relation it falls back to loses that credit and can only lower
//! the class. A name-only relation that sits beside a wrapped or inert
//! assertion can rank above a direct call with an inert assertion
//! (`reachable_unrevealed` to `weakly_exposed`), which is why every wrapper
//! stands down. This is checked on generated shapes, not proved.

use super::{has_path_attribute, source_may_splice_items};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionImplContext;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasArgList, HasGenericParams, HasName, HasVisibility},
};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Mutex;

/// How many aliases and imports one resolution follows.
const MAX_DEPTH: usize = 6;

/// Attributes that cannot remove, rename or replace the item they mark.
const INERT_ATTRIBUTES: [&str; 11] = [
    "derive",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "repr",
    "must_use",
    "non_exhaustive",
    "deprecated",
];

/// The type a name reads to when it is a type the test's own file declares.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rival {
    /// The declared type's name, `r#` removed.
    name: String,
    /// The range of the node holding the declaration (its module or block).
    scope: Option<TextRange>,
    /// A `struct`, `enum` or `union`; a `trait` is not read further.
    adt: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Reading {
    /// The name is a type the test's own file declares.
    TestFile(Rival),
    /// Anything else, or not settled.
    Elsewhere,
}

struct Context<'a> {
    root: SyntaxNode,
    facts: &'a FileFacts,
}

/// One use leaf: the path it imports and the name it binds.
struct Leaf {
    path: Vec<String>,
    glob: bool,
    renamed: bool,
}

/// What a scope binds in the type namespace for one name, plus its globs.
#[derive(Default)]
struct Binders {
    decls: Vec<SyntaxNode>,
    modules: Vec<SyntaxNode>,
    imports: Vec<Leaf>,
    other: usize,
    globs: Vec<Vec<String>>,
    unreadable: bool,
}

impl Binders {
    fn count(&self) -> usize {
        self.decls.len() + self.modules.len() + self.imports.len() + self.other
    }
}

/// A rival type's name and scope, and the owner name asked about.
type RivalKey = (String, Option<TextRange>, String);

/// One function item of the file.
struct FnFact {
    first_line: usize,
    token_line: usize,
    range: TextRange,
}

/// One method of an `impl` block.
struct ImplFn {
    name: String,
    /// The method is closed: primitive parameters and return, and a body of
    /// literals, its parameters, operators, parentheses, `if` and `match`.
    closed: bool,
}

/// One `impl` block of the file.
struct ImplFact {
    range: TextRange,
    scope: Option<TextRange>,
    /// The last segment of a path self type, `r#` removed.
    self_last: Option<String>,
    /// A one-segment path self type, no generics anywhere, no leading `::`.
    plain: bool,
    trait_impl: bool,
    inert: bool,
    has_macro_item: bool,
    functions: Vec<ImplFn>,
}

/// More declarations or `impl` blocks of one type name than this stand down.
const MAX_SAME_NAME_ITEMS: usize = 32;

/// Everything read from one test file, built once per file and run (#19619).
/// Holds ranges and strings only, so the memo can be shared across workers.
pub(in crate::analysis::classify) struct FileFacts {
    /// No spliced item, `#[path]`, out-of-line module or unaccounted `impl`
    /// keyword: the reader's picture of the file's items is complete.
    eligible: bool,
    /// The file declares or imports an item named like a built-in primitive.
    primitive_name_bound: bool,
    functions: HashMap<String, Vec<FnFact>>,
    impls: Vec<ImplFact>,
    /// Positions in `impls`, by the last segment of the self type.
    impls_by_type: HashMap<String, Vec<usize>>,
    readings: Mutex<HashMap<(TextRange, String, usize), Reading>>,
    declarations: Mutex<HashMap<String, usize>>,
    rivals: Mutex<HashMap<RivalKey, bool>>,
}

impl FileFacts {
    fn ineligible() -> Self {
        Self {
            eligible: false,
            primitive_name_bound: false,
            functions: HashMap::new(),
            impls: Vec::new(),
            impls_by_type: HashMap::new(),
            readings: Mutex::default(),
            declarations: Mutex::default(),
            rivals: Mutex::default(),
        }
    }

    fn build(
        source: &str,
        masked: &str,
        tree: &ast::SourceFile,
        line: impl Fn(TextSize) -> usize,
    ) -> Self {
        if source_may_splice_items(source, true)
            || has_path_attribute(source)
            || masked.len() != source.len()
            || masked.contains("macro_use")
            || masked.contains("extern crate")
        {
            return Self::ineligible();
        }
        let mut facts = Self::ineligible();
        let mut out_of_line_module = false;
        let mut impl_like = 0usize;
        for node in tree.syntax().descendants() {
            if let Some(function) = ast::Fn::cast(node.clone()) {
                if let (Some(name), Some(token)) = (function.name(), function.fn_token()) {
                    facts
                        .functions
                        .entry(name.text().trim_start_matches("r#").to_string())
                        .or_default()
                        .push(FnFact {
                            first_line: line(function.syntax().text_range().start()),
                            token_line: line(token.text_range().start()),
                            range: function.syntax().text_range(),
                        });
                }
            } else if let Some(module) = ast::Module::cast(node.clone()) {
                out_of_line_module |= module.item_list().is_none();
            } else if let Some(item) = ast::Impl::cast(node.clone()) {
                impl_like += 1;
                facts.impls.push(impl_fact(&item, masked));
            } else if ast::ImplTraitType::can_cast(node.kind()) {
                impl_like += 1;
            }
            if names_a_primitive(&node) {
                facts.primitive_name_bound = true;
            }
            if inner_attribute_may_remove_items(&node) {
                return Self::ineligible();
            }
        }
        for (position, item) in facts.impls.iter().enumerate() {
            if let Some(last) = &item.self_last {
                facts
                    .impls_by_type
                    .entry(last.clone())
                    .or_default()
                    .push(position);
            }
        }
        facts.eligible = !out_of_line_module && count_words(masked, "impl") == impl_like;
        facts
    }

    /// How many `struct`, `enum`, `union`, `trait`, `type` or `mod` keywords
    /// in the file's masked text are followed by the word `name`.
    fn declaration_count(&self, name: &str, compute: impl FnOnce() -> usize) -> usize {
        if let Ok(cache) = self.declarations.lock()
            && let Some(found) = cache.get(name)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.declarations.lock() {
            cache.insert(name.to_string(), answer);
        }
        answer
    }

    fn module_reading(
        &self,
        scope: &SyntaxNode,
        name: &str,
        depth: usize,
        compute: impl FnOnce() -> Reading,
    ) -> Reading {
        let key = (scope.text_range(), name.to_string(), depth);
        if let Ok(cache) = self.readings.lock()
            && let Some(found) = cache.get(&key)
        {
            return found.clone();
        }
        let answer = compute();
        if let Ok(mut cache) = self.readings.lock() {
            cache.insert(key, answer.clone());
        }
        answer
    }

    /// Positive evidence that `rival.name::owner(..)` runs a method the test
    /// file defines whose body is closed: exactly one inherent method named
    /// `owner` among the impls of the type, all readable, no trait impl of
    /// the type defining the name. An impl of the same spelled name in another
    /// scope is read to the type it names; one that reads to a different
    /// test-file type is not the rival's.
    fn rival_is_closed(&self, context: &Context, rival: &Rival, owner: &str) -> bool {
        if !rival.adt || self.primitive_name_bound {
            return false;
        }
        let key = (rival.name.clone(), rival.scope, owner.to_string());
        if let Ok(cache) = self.rivals.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        let answer = self.compute_rival(context, rival, owner);
        if let Ok(mut cache) = self.rivals.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    fn compute_rival(&self, context: &Context, rival: &Rival, owner: &str) -> bool {
        let Some(positions) = self.impls_by_type.get(&rival.name) else {
            return false;
        };
        if positions.len() > MAX_SAME_NAME_ITEMS {
            return false;
        }
        let mut methods = Vec::new();
        for item in positions.iter().filter_map(|at| self.impls.get(*at)) {
            let defines_owner = item.functions.iter().any(|function| function.name == owner);
            if item.trait_impl && !defines_owner {
                continue;
            }
            if !item.plain {
                return false;
            }
            if item.scope != rival.scope {
                match impl_reading(context, item.range, &rival.name) {
                    Reading::TestFile(other) if other != *rival => continue,
                    Reading::TestFile(_) => {}
                    Reading::Elsewhere => return false,
                }
            }
            if item.trait_impl || !item.inert || item.has_macro_item {
                return false;
            }
            methods.extend(
                item.functions
                    .iter()
                    .filter(|function| function.name == owner),
            );
        }
        matches!(methods.as_slice(), [only] if only.closed)
    }
}

/// The type the one-segment self type `name` of the `impl` at `range` names.
fn impl_reading(context: &Context, range: TextRange, name: &str) -> Reading {
    let Some(node) = context.root.covering_element(range).into_node() else {
        return Reading::Elsewhere;
    };
    if !ast::Impl::can_cast(node.kind()) {
        return Reading::Elsewhere;
    }
    let chain = scope_chain(node.ancestors().skip(1));
    resolve_name(context, &chain, name, 0)
}

fn impl_fact(item: &ast::Impl, masked: &str) -> ImplFact {
    let path = match item.self_ty() {
        Some(ast::Type::PathType(path_type)) => path_type.path(),
        _ => None,
    };
    let self_last = path
        .as_ref()
        .and_then(ast::Path::segment)
        .and_then(|segment| segment.name_ref())
        .map(|name| name.text().trim_start_matches("r#").to_string());
    let plain = item.generic_param_list().is_none()
        && path
            .as_ref()
            .and_then(path_segments)
            .is_some_and(|segments| segments.len() == 1);
    let mut functions = Vec::new();
    let mut has_macro_item = false;
    if let Some(list) = item.assoc_item_list() {
        for assoc in list.assoc_items() {
            match assoc {
                ast::AssocItem::Fn(function) => {
                    let Some(name) = function.name() else {
                        continue;
                    };
                    functions.push(ImplFn {
                        name: name.text().trim_start_matches("r#").to_string(),
                        closed: method_is_closed(&function, masked),
                    });
                }
                ast::AssocItem::MacroCall(_) => has_macro_item = true,
                _ => {}
            }
        }
    }
    ImplFact {
        range: item.syntax().text_range(),
        scope: item.syntax().parent().map(|parent| parent.text_range()),
        self_last,
        plain,
        trait_impl: item.trait_().is_some(),
        inert: attributes_are_inert(item.syntax()) && enclosing_items_are_inert(item.syntax()),
        has_macro_item,
        functions,
    }
}

/// The built-in primitive type names a closed method may spell.
const PRIMITIVES: [&str; 16] = [
    "bool", "char", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128",
    "isize", "f32", "f64",
];

/// A spelled type that is exactly one plain primitive name (`&str` is not).
fn is_plain_primitive(ty: Option<ast::Type>) -> bool {
    let Some(ast::Type::PathType(path_type)) = ty else {
        return false;
    };
    let text = path_type.syntax().text().to_string();
    PRIMITIVES.contains(&text.as_str())
}

/// Whether `node` declares, imports or renames to a name of a primitive or of
/// an assertion macro: a name token or a `use` path segment spelled like one.
fn names_a_primitive(node: &SyntaxNode) -> bool {
    // An assertion macro name counts too: an import or item of that name can
    // rebind the macro the test body is read by.
    let spelled = |text: String| {
        let text = text.trim_start_matches("r#");
        PRIMITIVES.contains(&text) || ASSERTION_MACROS.contains(&text)
    };
    // An attribute name the form trusts (`test` and the inert ones) counts
    // when a `use` binds it: `use pm::test;` or `use pm::derive;` makes the
    // attribute a proc macro that can rewrite the item.
    let attribute = |text: String| {
        let text = text.trim_start_matches("r#");
        text == "test" || INERT_ATTRIBUTES.contains(&text)
    };
    let in_use = || node.ancestors().any(|up| ast::Use::can_cast(up.kind()));
    if let Some(name) = ast::Name::cast(node.clone()) {
        let text = name.text().to_string();
        return spelled(text.clone()) || (attribute(text) && in_use());
    }
    ast::NameRef::cast(node.clone()).is_some_and(|name| {
        let text = name.text().to_string();
        (spelled(text.clone()) || attribute(text)) && in_use()
    })
}

/// A method whose body cannot run code of another crate, by its form: no
/// generics, `where`, `self` receiver, attribute (a doc comment is not one),
/// `async`, `unsafe` or `extern`; plainly spelled primitive parameter and
/// return types; and a body whose every identifier is a parameter name or one
/// of `if else match true false return`, whose every other word is a number
/// and whose punctuation is operators, parentheses and braces only.
fn method_is_closed(function: &ast::Fn, masked: &str) -> bool {
    use ast::HasAttrs;
    // A method the test cannot see is skipped by method resolution, which
    // then picks a trait method of the name (`impl Tr for C {}` whose default
    // may call the crate, from any file of the test crate). Only a plain
    // `pub` method is visible wherever the type is.
    let plain_pub = function
        .visibility()
        .is_some_and(|visibility| visibility.syntax().text() == "pub");
    if !plain_pub
        || function.attrs().next().is_some()
        || function.generic_param_list().is_some()
        || function.where_clause().is_some()
        || function.async_token().is_some()
        || function.unsafe_token().is_some()
        || function.abi().is_some()
        || function
            .syntax()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::ERROR)
    {
        return false;
    }
    let Some(list) = function.param_list() else {
        return false;
    };
    if list.self_param().is_some()
        || !is_plain_primitive(function.ret_type().and_then(|ret| ret.ty()))
    {
        return false;
    }
    let mut parameters = BTreeSet::new();
    for parameter in list.params() {
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return false;
        };
        let Some(name) = pattern.name() else {
            return false;
        };
        let text = name.text().to_string();
        if pattern.ref_token().is_some()
            || pattern.pat().is_some()
            || text.starts_with("r#")
            || !is_plain_primitive(parameter.ty())
        {
            return false;
        }
        parameters.insert(text);
    }
    let Some(body) = function.body() else {
        return false;
    };
    let range = body.syntax().text_range();
    let Some(text) = masked.get(usize::from(range.start())..usize::from(range.end())) else {
        return false;
    };
    method_body_is_closed(text, &parameters)
}

/// Whether a sibling-module rival is visible at compile time on this reading
/// (inert attributes on its `impl` and function; `cfg`-gated bodies stand down).
pub(super) fn production_sibling_rival_is_callable(rival: &FunctionSummary) -> bool {
    indexed_attrs_are_inert(&rival.attrs) && indexed_attrs_are_inert(&rival.impl_attrs)
}

/// #19948: whether a call through a sibling-module rival path should withhold
/// #19641 credit. Withholds unless the rival method body is a tail call that
/// forwards the method's own parameters unchanged to the owner, or through one
/// in-scope helper or closure hop with the same rule.
pub(super) fn production_rival_method_withholds_credit(
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
) -> bool {
    production_sibling_rival_is_callable(rival)
        && !production_sibling_rival_reaches_owner(index, owner, rival)
}

/// Positive evidence that the rival's method body forwards execution to the
/// owner (#19948). Any other mention of the owner's path in the body does not
/// count.
pub(super) fn production_sibling_rival_reaches_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
) -> bool {
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let Some(owner_path) = super::module_path_of(owner, true) else {
        return false;
    };
    let owner_name = owner.name.trim_start_matches("r#");
    let self_type = self_type.trim_start_matches("r#");
    rival_method_forwards_to_owner(index, owner, rival, &owner_path, self_type, owner_name, 0)
}

fn rival_method_forwards_to_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let Some((tree, function)) = rival_method_syntax(index, rival) else {
        return false;
    };
    let Some(param_names) = function_param_names(&function) else {
        return false;
    };
    let Some(body) = function.body() else {
        return false;
    };
    expr_forwards_as_method_body(
        ast::Expr::BlockExpr(body),
        &tree,
        index,
        owner,
        rival,
        owner_path,
        self_type,
        owner_name,
        &param_names,
        depth,
    )
}

fn rival_method_syntax(
    index: &RustIndex,
    rival: &FunctionSummary,
) -> Option<(ast::SourceFile, ast::Fn)> {
    let snapshot = index.source_syntax.get(index, &rival.file)?;
    let tree = snapshot.tree()?;
    let rival_name = rival.name.trim_start_matches("r#");
    let line_range = rival.start_line..=rival.end_line;
    let function = function_in_span(&tree, &line_range, rival_name, |offset| {
        snapshot.line(offset)
    })?;
    if let Some(impl_block) = function.syntax().ancestors().find_map(ast::Impl::cast) {
        if impl_block.trait_().is_some() || impl_block.self_ty().is_none() {
            return None;
        }
        let impl_node = impl_block.syntax();
        if !(attributes_are_inert(impl_node) && enclosing_items_are_inert(impl_node)) {
            return None;
        }
    }
    Some((tree, function))
}

fn function_param_names(function: &ast::Fn) -> Option<Vec<String>> {
    function
        .param_list()
        .and_then(|list| binding_names_from_param_list(list.params()))
}

fn closure_param_names(closure: &ast::ClosureExpr) -> Option<Vec<String>> {
    closure
        .param_list()
        .and_then(|list| binding_names_from_param_list(list.params()))
}

fn binding_names_from_param_list(params: impl Iterator<Item = ast::Param>) -> Option<Vec<String>> {
    let names: Vec<String> = params
        .filter_map(|parameter| parameter.pat())
        .filter_map(|pattern| match pattern {
            ast::Pat::IdentPat(ident) => ident
                .name()
                .map(|name| name.text().trim_start_matches("r#").to_string()),
            _ => None,
        })
        .collect();
    (!names.is_empty()).then_some(names)
}

fn expr_forwards_as_method_body(
    body: ast::Expr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    param_names: &[String],
    depth: usize,
) -> bool {
    let ast::Expr::BlockExpr(block) = body else {
        return false;
    };
    block_stmt_list_forwards(
        block,
        tree,
        index,
        owner,
        rival,
        owner_path,
        self_type,
        owner_name,
        param_names,
        depth,
    )
}

fn block_stmt_list_forwards(
    block: ast::BlockExpr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    param_names: &[String],
    depth: usize,
) -> bool {
    let Some(stmt_list) = block.stmt_list() else {
        return false;
    };
    if block_masked_body_escapes(stmt_list.syntax()) {
        return false;
    }
    let statements: Vec<_> = stmt_list.statements().collect();
    let Some(tail) = stmt_list.tail_expr() else {
        return false;
    };
    match statements.len() {
        0 => tail_call_forwards(
            &tail,
            tree,
            index,
            owner,
            rival,
            owner_path,
            self_type,
            owner_name,
            param_names,
            depth,
        ),
        1 => {
            let stmt = &statements[0];
            let Some(let_stmt) = ast::LetStmt::cast(stmt.syntax().clone()) else {
                return false;
            };
            let Some(binding) = let_pat_ident(let_stmt.pat()) else {
                return false;
            };
            let Some(init) = let_stmt.initializer() else {
                return false;
            };
            let ast::Expr::ClosureExpr(closure) = init else {
                return false;
            };
            let Some(closure_body) = closure.body() else {
                return false;
            };
            let Some(closure_params) = closure_param_names(&closure) else {
                return false;
            };
            if !closure_body_forwards(
                closure_body,
                tree,
                index,
                owner,
                rival,
                owner_path,
                self_type,
                owner_name,
                &closure_params,
                depth,
            ) {
                return false;
            }
            tail_binding_call_with_params(&tail, &binding, param_names)
        }
        _ => false,
    }
}

fn closure_body_forwards(
    body: ast::Expr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    param_names: &[String],
    depth: usize,
) -> bool {
    match body {
        ast::Expr::BlockExpr(block) => block_stmt_list_forwards(
            block,
            tree,
            index,
            owner,
            rival,
            owner_path,
            self_type,
            owner_name,
            param_names,
            depth,
        ),
        other => tail_call_forwards(
            &other,
            tree,
            index,
            owner,
            rival,
            owner_path,
            self_type,
            owner_name,
            param_names,
            depth,
        ),
    }
}

fn block_masked_body_escapes(stmt_list: &SyntaxNode) -> bool {
    let masked = mask_comments_and_strings(&stmt_list.text().to_string());
    masked.contains('?')
        || ast::ReturnExpr::cast(stmt_list.clone()).is_some()
        || stmt_list
            .descendants()
            .any(|node| ast::ReturnExpr::can_cast(node.kind()))
}

fn let_pat_ident(pat: Option<ast::Pat>) -> Option<String> {
    match pat? {
        ast::Pat::IdentPat(ident) => ident
            .name()
            .map(|name| name.text().trim_start_matches("r#").to_string()),
        _ => None,
    }
}

fn tail_binding_call_with_params(tail: &ast::Expr, binding: &str, param_names: &[String]) -> bool {
    let ast::Expr::CallExpr(call) = tail else {
        return false;
    };
    let Some(callee) = call.expr() else {
        return false;
    };
    let ast::Expr::PathExpr(path_expr) = callee else {
        return false;
    };
    let Some(path) = path_expr.path() else {
        return false;
    };
    let Some(segments) = path_segments(&path) else {
        return false;
    };
    segments.len() == 1 && segments[0] == binding && call_args_are_param_idents(call, param_names)
}

fn tail_call_forwards(
    tail: &ast::Expr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    owner: &FunctionSummary,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    param_names: &[String],
    depth: usize,
) -> bool {
    let ast::Expr::CallExpr(call) = tail else {
        return false;
    };
    if qualified_path_call_forwards_to_owner(
        call,
        tree,
        index,
        rival,
        owner_path,
        self_type,
        owner_name,
        param_names,
    ) {
        return true;
    }
    let Some((helper_module, helper_name)) =
        helper_call_target(call, tree, index, rival, param_names)
    else {
        return false;
    };
    let Some(helper) = unique_helper_fn(index, rival, &helper_module, &helper_name) else {
        return false;
    };
    rival_method_forwards_to_owner(
        index,
        owner,
        helper,
        owner_path,
        self_type,
        owner_name,
        depth + 1,
    )
}

fn qualified_path_call_forwards_to_owner(
    call: &ast::CallExpr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    rival: &FunctionSummary,
    owner_path: &[String],
    self_type: &str,
    owner_name: &str,
    param_names: &[String],
) -> bool {
    let Some(callee) = call.expr() else {
        return false;
    };
    let ast::Expr::PathExpr(path_expr) = callee else {
        return false;
    };
    let Some(path) = path_expr.path() else {
        return false;
    };
    let Some(segments) = path_segments(&path) else {
        return false;
    };
    if segments.len() < 2 {
        return false;
    }
    let (module_part, tail) = segments.split_at(segments.len() - 2);
    if tail[0] != self_type || tail[1] != owner_name {
        return false;
    }
    let Some(resolved) = resolve_module_path_from_rival(tree, index, rival, module_part) else {
        return false;
    };
    resolved == owner_path && call_args_are_param_idents(call, param_names)
}

fn helper_call_target(
    call: &ast::CallExpr,
    tree: &ast::SourceFile,
    index: &RustIndex,
    rival: &FunctionSummary,
    param_names: &[String],
) -> Option<(Vec<String>, String)> {
    if !call_args_are_param_idents(call, param_names) {
        return None;
    }
    let Some(callee) = call.expr() else {
        return None;
    };
    let ast::Expr::PathExpr(path_expr) = callee else {
        return None;
    };
    let Some(path) = path_expr.path() else {
        return None;
    };
    let Some(segments) = path_segments(&path) else {
        return None;
    };
    let callee_name = segments.last()?.clone();
    if callee_name == "Self" {
        return None;
    }
    let module_part = &segments[..segments.len().saturating_sub(1)];
    let rival_module = super::module_path_of(rival, true)?;
    let resolved = if module_part.is_empty() {
        rival_module
    } else {
        resolve_module_path_from_rival(tree, index, rival, module_part)?
    };
    Some((resolved, callee_name))
}

fn call_args_are_param_idents(call: &ast::CallExpr, param_names: &[String]) -> bool {
    let Some(arg_list) = call.arg_list() else {
        return false;
    };
    let args: Vec<String> = arg_list
        .args()
        .filter_map(|arg| match arg {
            ast::Expr::PathExpr(path) => path
                .path()
                .and_then(|path| path_segments(&path))
                .filter(|segments| segments.len() == 1)
                .map(|segments| segments[0].clone()),
            _ => None,
        })
        .collect();
    args == param_names
}

fn resolve_module_path_from_rival(
    tree: &ast::SourceFile,
    index: &RustIndex,
    rival: &FunctionSummary,
    path: &[String],
) -> Option<Vec<String>> {
    let start = super::module_path_of(rival, true)?;
    let function = rival_method_syntax(index, rival).map(|(_, function)| function)?;
    resolve_module_path_segments(tree, index, rival, &function, &start, path)
}

fn resolve_module_path_segments(
    tree: &ast::SourceFile,
    index: &RustIndex,
    rival: &FunctionSummary,
    function: &ast::Fn,
    start: &[String],
    path: &[String],
) -> Option<Vec<String>> {
    let mut current = start.to_vec();
    for segment in path {
        match segment.as_str() {
            "super" => {
                current.pop();
            }
            "crate" => current.clear(),
            "self" => {}
            name => {
                let mut child = current.clone();
                child.push(name.to_string());
                if file_has_module_path(index, &rival.file, &child)
                    || rival_inline_module_named(tree, &current, name)
                {
                    current = child;
                } else if let Some(import_path) = rival_import_path_for_name(function, name) {
                    current = resolve_module_path_segments(
                        tree,
                        index,
                        rival,
                        function,
                        &current,
                        &import_path,
                    )?;
                } else {
                    return None;
                }
            }
        }
    }
    Some(current)
}

fn file_has_module_path(index: &RustIndex, file: &Path, path: &[String]) -> bool {
    index.functions().iter().any(|function| {
        function.file == file && super::module_path_of(function, true).as_deref() == Some(path)
    })
}

fn rival_inline_module_named(tree: &ast::SourceFile, parent_path: &[String], name: &str) -> bool {
    let Some(module) = module_node_at_path(tree, parent_path) else {
        return false;
    };
    items(module.syntax()).any(|item| {
        matches!(item, ast::Item::Module(inner) if inner
            .name()
            .is_some_and(|ident| ident.text().trim_start_matches("r#") == name))
    })
}

fn module_node_at_path(tree: &ast::SourceFile, path: &[String]) -> Option<ast::Module> {
    let mut current = tree.syntax().clone();
    for segment in path {
        let next = items(&current).find_map(|item| match item {
            ast::Item::Module(module)
                if module
                    .name()
                    .is_some_and(|name| name.text().trim_start_matches("r#") == segment) =>
            {
                Some(module)
            }
            _ => None,
        })?;
        current = next.syntax().clone();
    }
    ast::Module::cast(current)
}

fn rival_import_path_for_name(function: &ast::Fn, name: &str) -> Option<Vec<String>> {
    for module in function.syntax().ancestors().filter_map(ast::Module::cast) {
        let binders = binders_in(module.syntax(), name);
        if binders.unreadable || !binders.globs.is_empty() {
            return None;
        }
        if binders.count() != 1 {
            continue;
        }
        if !binders.modules.is_empty() {
            return None;
        }
        if let Some(leaf) = binders.imports.into_iter().next() {
            return Some(leaf.path);
        }
    }
    None
}

fn unique_helper_fn<'a>(
    index: &'a RustIndex,
    rival: &FunctionSummary,
    module_path: &[String],
    name: &str,
) -> Option<&'a FunctionSummary> {
    let mut matches = index.functions().iter().filter(|function| {
        function.file == rival.file
            && function.name.trim_start_matches("r#") == name
            && function.item.container == crate::analysis::facts::FunctionContainer::Free
            && super::module_path_of(function, true).as_deref() == Some(module_path)
    });
    let (Some(helper), None) = (matches.next(), matches.next()) else {
        return None;
    };
    Some(helper)
}

fn indexed_attrs_are_inert(attrs: &[String]) -> bool {
    attrs.iter().all(|line| attribute_line_is_inert(line))
}

fn attribute_line_is_inert(line: &str) -> bool {
    let compact: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    if compact.is_empty() {
        return true;
    }
    if compact.starts_with("#![") {
        return false;
    }
    let Some(rest) = compact.strip_prefix("#[") else {
        return true;
    };
    let Some(end) = rest.find(']') else {
        return false;
    };
    let head = &rest[..end];
    let name = head.split(['(', '=']).next().unwrap_or(head);
    INERT_ATTRIBUTES.contains(&name)
}

fn function_in_span(
    tree: &ast::SourceFile,
    lines: &std::ops::RangeInclusive<usize>,
    name: &str,
    line_at: impl Fn(TextSize) -> usize,
) -> Option<ast::Fn> {
    tree.syntax().descendants().find_map(|node| {
        let function = ast::Fn::cast(node)?;
        let token = function.fn_token()?;
        let line = line_at(token.text_range().start());
        let matches_line = lines.contains(&line);
        let matches_name = function
            .name()
            .is_some_and(|found| found.text().trim_start_matches("r#") == name);
        (matches_line && matches_name).then_some(function)
    })
}

/// The closed method body text (comments and strings masked, braces included).
fn method_body_is_closed(body: &str, parameters: &BTreeSet<String>) -> bool {
    const KEYWORDS: [&str; 6] = ["if", "else", "match", "true", "false", "return"];
    let chars: Vec<char> = body.chars().collect();
    let mut at = 0usize;
    while let Some(&ch) = chars.get(at) {
        if is_ident_char(ch) {
            let start = at;
            while chars.get(at).copied().is_some_and(is_ident_char) {
                at += 1;
            }
            let word: String = chars.get(start..at).unwrap_or_default().iter().collect();
            if word.starts_with(|first: char| first.is_ascii_digit()) {
                continue;
            }
            let is_parameter = parameters.contains(&word);
            if !is_parameter && word != "_" && !KEYWORDS.contains(&word.as_str()) {
                return false;
            }
            let next = chars.get(at..).unwrap_or_default();
            let following = next.iter().find(|ch| !ch.is_whitespace());
            let after_that = next.iter().skip_while(|ch| ch.is_whitespace()).nth(1);
            // A parameter is never called, braced like a struct literal or
            // followed by a macro bang.
            if is_parameter
                && (matches!(following, Some('(' | '{'))
                    || (matches!(following, Some('!')) && after_that != Some(&'=')))
            {
                return false;
            }
            continue;
        }
        let before = at.checked_sub(1).and_then(|back| chars.get(back)).copied();
        let after = chars.get(at + 1).copied();
        let allowed = match ch {
            c if c.is_whitespace() => true,
            '(' | ')' | '{' | '}' | '+' | '-' | '*' | '/' | '%' | '<' | '>' | '=' | '!' | '&'
            | '|' | '^' | ',' | ';' | '"' => true,
            '.' => {
                before.is_some_and(|c| c.is_ascii_digit() || c == '.')
                    || after.is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '=')
            }
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The identifier-like words of `text`, `r#` removed.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_ident_char(ch))
        .filter(|word| !word.is_empty())
}

fn count_words(text: &str, word: &str) -> usize {
    let plain = text.replace("r#", "");
    words(&plain).filter(|found| *found == word).count()
}

/// How many `struct`, `enum`, `union`, `trait`, `type` or `mod` keywords in
/// `text` are followed by the word `name`.
fn count_declaration_words(text: &str, name: &str) -> usize {
    let plain = text.replace("r#", "");
    let mut previous = "";
    let mut count = 0;
    for word in words(&plain) {
        if word == name
            && matches!(
                previous,
                "struct" | "enum" | "union" | "trait" | "type" | "mod"
            )
        {
            count += 1;
        }
        previous = word;
    }
    count
}

/// The assertion macros a closed test body is made of.
const ASSERTION_MACROS: [&str; 6] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether the text of a test fn body (braces included; `raw` is the
/// unmasked text, `masked` the same with comments and strings erased) is
/// nothing but assertion macros whose arguments hold only calls
/// `type_name::owner(..)`, literals, operators, parentheses and `!`. At least
/// one such call must be there. A textual check, run before any tree work.
fn test_body_is_closed(raw: &str, masked: &str, type_name: &str, owner: &str) -> bool {
    // The text between the first `{` and the last `}`; a body held without
    // its braces is read whole.
    let (open, close) = match (masked.find('{'), masked.rfind('}')) {
        (Some(open), Some(close)) if open < close => (open + 1, close),
        (None, None) => (0, masked.len()),
        _ => return false,
    };
    let (Some(inner), Some(raw_inner)) = (masked.get(open..close), raw.get(open..close)) else {
        return false;
    };
    // A `{` or `}` left in a string is a format capture of a name.
    if raw_inner.contains(['{', '}']) {
        return false;
    }
    let chars: Vec<char> = inner.chars().collect();
    let mut at = 0usize;
    let mut calls = 0usize;
    loop {
        while chars.get(at).is_some_and(|ch| ch.is_whitespace()) {
            at += 1;
        }
        if at >= chars.len() {
            return calls > 0;
        }
        let Some(name) = read_word(&chars, &mut at) else {
            return false;
        };
        if !ASSERTION_MACROS.contains(&name.as_str()) {
            return false;
        }
        skip_whitespace(&chars, &mut at);
        if chars.get(at) != Some(&'!') {
            return false;
        }
        at += 1;
        skip_whitespace(&chars, &mut at);
        if chars.get(at) != Some(&'(') {
            return false;
        }
        let Some(found) = read_assertion_arguments(&chars, &mut at, type_name, owner) else {
            return false;
        };
        calls += found;
        skip_whitespace(&chars, &mut at);
        if chars.get(at) == Some(&';') {
            at += 1;
        }
    }
}

fn skip_whitespace(chars: &[char], at: &mut usize) {
    while chars.get(*at).is_some_and(|ch| ch.is_whitespace()) {
        *at += 1;
    }
}

/// The identifier-like word at `at`, `None` when there is none.
fn read_word(chars: &[char], at: &mut usize) -> Option<String> {
    let start = *at;
    while chars.get(*at).copied().is_some_and(is_ident_char) {
        *at += 1;
    }
    (*at > start).then(|| chars.get(start..*at).unwrap_or_default().iter().collect())
}

/// Reads a parenthesized assertion argument list that starts at the `(` at
/// `at` and leaves `at` after its closing `)`; the number of owner calls in it,
/// `None` when anything else is there.
fn read_assertion_arguments(
    chars: &[char],
    at: &mut usize,
    type_name: &str,
    owner: &str,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut calls = 0usize;
    while let Some(&ch) = chars.get(*at) {
        if is_ident_char(ch) {
            let start = *at;
            let word = read_word(chars, at)?;
            if word.starts_with(|first: char| first.is_ascii_digit()) {
                continue;
            }
            if matches!(word.as_str(), "true" | "false") {
                continue;
            }
            // `Type::owner(` with nothing before the type but an operator.
            let before = chars
                .get(..start)?
                .iter()
                .rev()
                .find(|c| !c.is_whitespace());
            if word != type_name || before == Some(&':') {
                return None;
            }
            skip_whitespace(chars, at);
            if chars.get(*at..*at + 2)? != [':', ':'] {
                return None;
            }
            *at += 2;
            skip_whitespace(chars, at);
            if read_word(chars, at)? != owner {
                return None;
            }
            skip_whitespace(chars, at);
            if chars.get(*at) != Some(&'(') {
                return None;
            }
            calls += 1;
            continue;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    *at += 1;
                    return Some(calls);
                }
            }
            c if c.is_whitespace() => {}
            ',' | '!' | '+' | '-' | '*' | '/' | '%' | '<' | '>' | '=' | '&' | '^' | '"' => {}
            '.' => {
                let before = at.checked_sub(1).and_then(|back| chars.get(back));
                let after = chars.get(*at + 1);
                if !(before.is_some_and(|c| c.is_ascii_digit() || *c == '.')
                    || after.is_some_and(|c| c.is_ascii_digit() || *c == '.' || *c == '='))
                {
                    return None;
                }
            }
            _ => return None,
        }
        *at += 1;
    }
    None
}

/// Whether the test fn is a plain module-level `#[test] fn name() { .. }`.
fn test_fn_is_plain(function: &ast::Fn) -> bool {
    use ast::HasAttrs;
    let mut attributes = function.attrs();
    let only_test = attributes.next().is_some_and(|attr| {
        let text = attr.syntax().text().to_string();
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            == "#[test]"
    }) && attributes.next().is_none();
    only_test
        && function.async_token().is_none()
        && function.const_token().is_none()
        && function.unsafe_token().is_none()
        && function.abi().is_none()
        && function.generic_param_list().is_none()
        && function.where_clause().is_none()
        && function.ret_type().is_none()
        && function
            .param_list()
            .is_some_and(|list| list.self_param().is_none() && list.params().next().is_none())
        && function
            .syntax()
            .parent()
            .is_some_and(|parent| is_module_scope(&parent))
}

/// Whether every call of `owner`'s name in `test` is `impl_type::name(..)`
/// inside a closed test body (see the module docs), the qualifier reads to a
/// type the test's own file declares, and that type's method of the name is
/// closed. `true` withholds the owner; anything not read keeps the credit.
pub(in crate::analysis) fn qualified_calls_bind_test_file_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
) -> bool {
    let type_name = impl_type.trim_start_matches("r#");
    if test.file == owner.file || test.generated.is_some() {
        return false;
    }
    // The textual form first: a body that is not closed never touches a tree.
    let body_masked = mask_comments_and_strings(&test.body);
    if !test_body_is_closed(&test.body, &body_masked, type_name, &owner.name) {
        return false;
    }
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let source: &str = &file.source;
    if !source.contains(type_name) {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, &test.file) else {
        return false;
    };
    let masked =
        snapshot.masked_source(|| crate::analysis::extract::mask_comments_and_strings(source));
    let Some(tree) = snapshot.tree() else {
        return false;
    };
    let facts = index.call_identity_memos.test_file_facts(&test.file, || {
        FileFacts::build(source, masked, &tree, |offset| snapshot.line(offset))
    });
    if !facts.eligible {
        return false;
    }
    let declarations =
        facts.declaration_count(type_name, || count_declaration_words(masked, type_name));
    if declarations == 0 || declarations > MAX_SAME_NAME_ITEMS {
        return false;
    }
    let test_name = test.name.trim_start_matches("r#");
    let Some(candidates) = facts.functions.get(test_name) else {
        return false;
    };
    let mut matching = candidates
        .iter()
        .filter(|item| (item.first_line..=item.token_line).contains(&test.start_line));
    let (Some(function), None) = (matching.next(), matching.next()) else {
        return false;
    };
    let Some(function_node) = tree
        .syntax()
        .covering_element(function.range)
        .into_node()
        .and_then(ast::Fn::cast)
    else {
        return false;
    };
    // The tree's fn must be the closed form too, not only the indexed body.
    let range = usize::from(function.range.start())..usize::from(function.range.end());
    let (Some(text), Some(masked_fn)) = (source.get(range.clone()), masked.get(range)) else {
        return false;
    };
    if !test_fn_is_plain(&function_node)
        || !test_body_is_closed(text, masked_fn, type_name, &owner.name)
    {
        return false;
    }
    // Another file that mounts this one compiles its text again, under that
    // file's macros (`macro_rules! assert` before `mod x;`), crate and
    // edition.
    let mounts = index
        .call_identity_memos
        .test_file_mounts(|| Mounts::build(index));
    if mounts.may_mount(&test.file) {
        return false;
    }
    // Edition 2015 reads `use a::C` from the crate root, not the module.
    if !index
        .member_crates
        .foreign_dependency_names(&test.file)
        .extern_prelude_paths
    {
        return false;
    }
    let context = Context {
        root: tree.syntax().clone(),
        facts: &facts,
    };
    // The body holds no `let`, `use` or item, so the name is read at the
    // module the test fn sits in.
    let chain = scope_chain(function_node.syntax().ancestors().skip(1));
    match resolve_name(&context, &chain, type_name, 0) {
        Reading::TestFile(rival) => facts.rival_is_closed(&context, &rival, &owner.name),
        Reading::Elsewhere => false,
    }
}

/// What the indexed files say about mounting other files as modules.
#[derive(Debug, Default)]
pub(in crate::analysis) struct Mounts {
    /// Some indexed file may mount any file or change what the mounted text
    /// means: a `#[path]`, the word `include` (`include!`, `use std::include
    /// as inc;`, a macro argument), a `macro_use`, a `macro_rules!` named
    /// like an assertion macro, or a `mod $name;` / `#[$meta]` a macro
    /// builds; or a file that may mount others in an edition 2015 package.
    any_path_or_include: bool,
    /// Every name an out-of-line `mod name;` declares, anywhere, lowercased
    /// (a case-insensitive file system opens `tests/x.rs` for `mod X;`).
    declared: BTreeSet<String>,
}

impl Mounts {
    fn build(index: &RustIndex) -> Self {
        let mut mounts = Self::default();
        for (path, file) in index.files().iter() {
            let source: &str = &file.source;
            // A file can mount another through a macro of an unindexed crate
            // and reads it under its own package's edition; edition 2015
            // reads `use a::C` from the crate root. Any indexed file outside
            // an edition 2018+ package switches the reader off.
            if !index
                .member_crates
                .foreign_dependency_names(path)
                .extern_prelude_paths
            {
                mounts.any_path_or_include = true;
                return mounts;
            }
            if !["mod", "include", "path", "macro"]
                .iter()
                .any(|word| source.contains(word))
            {
                continue;
            }
            let masked = mask_comments_and_strings(source);
            if has_path_attribute(source)
                || mentions_include(&masked)
                || masked.contains("macro_use")
                || defines_assertion_macro(&masked)
                || builds_attribute_from_fragment(&masked)
                || out_of_line_module_names(&masked, &mut mounts.declared)
            {
                mounts.any_path_or_include = true;
                return mounts;
            }
        }
        mounts
    }

    /// Whether another file may compile `file`'s text as a module: any
    /// `#[path]` or `include!` in the workspace, or a `mod` declaration named
    /// like the file's stem or, for `mod.rs` and `main.rs`, its directory.
    fn may_mount(&self, file: &std::path::Path) -> bool {
        if self.any_path_or_include {
            return true;
        }
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(|stem| stem.trim_start_matches("r#"));
        // `mod x;` opens `x/mod.rs`; a `main.rs` is read the same way.
        let directory = file
            .parent()
            .and_then(std::path::Path::file_name)
            .and_then(|name| name.to_str())
            .filter(|_| matches!(stem, Some("mod" | "main")));
        [stem, directory]
            .into_iter()
            .flatten()
            .any(|name| self.declared.contains(&name.to_lowercase()))
    }
}

/// Whether masked text holds the whole word `include`: `include!`, an
/// import of it under another name, or a macro argument that may become one
/// (`include_str` and `include_bytes` read data and are other words).
fn mentions_include(masked: &str) -> bool {
    masked.match_indices("include").any(|(at, _)| {
        let before = masked.get(..at).and_then(|text| text.chars().next_back());
        let after = masked
            .get(at + "include".len()..)
            .and_then(|text| text.chars().next());
        !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
    })
}

/// Whether masked text defines `macro_rules! name` for an assertion macro's
/// name: from that point on it replaces the macro in every module declared
/// after it, a mounted file included.
fn defines_assertion_macro(masked: &str) -> bool {
    let chars: Vec<char> = masked.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let Some(word) = read_word(&chars, &mut at) else {
            at += 1;
            continue;
        };
        if word != "macro_rules" {
            continue;
        }
        let mut cursor = at;
        skip_whitespace(&chars, &mut cursor);
        if chars.get(cursor) != Some(&'!') {
            continue;
        }
        cursor += 1;
        skip_whitespace(&chars, &mut cursor);
        let Some(mut name) = read_word(&chars, &mut cursor) else {
            continue;
        };
        if name == "r" && chars.get(cursor) == Some(&'#') {
            cursor += 1;
            name = read_word(&chars, &mut cursor).unwrap_or_default();
        }
        if ASSERTION_MACROS.contains(&name.as_str()) {
            return true;
        }
    }
    false
}

/// Whether masked text has an attribute whose content starts with a macro
/// fragment (`#[$a]`, `#![$a]`): a macro can spell `path = ".."` there.
fn builds_attribute_from_fragment(masked: &str) -> bool {
    let chars: Vec<char> = masked.chars().collect();
    chars.iter().enumerate().any(|(at, ch)| {
        if *ch != '#' {
            return false;
        }
        let mut cursor = at + 1;
        skip_whitespace(&chars, &mut cursor);
        if chars.get(cursor) == Some(&'!') {
            cursor += 1;
            skip_whitespace(&chars, &mut cursor);
        }
        if chars.get(cursor) != Some(&'[') {
            return false;
        }
        cursor += 1;
        skip_whitespace(&chars, &mut cursor);
        chars.get(cursor) == Some(&'$')
    })
}

/// The names of `mod name;` declarations (no inline body) in masked text,
/// lowercased. `true` when a `mod` is followed by a macro fragment
/// (`mod $n;`), which can name any file.
fn out_of_line_module_names(masked: &str, out: &mut BTreeSet<String>) -> bool {
    let chars: Vec<char> = masked.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let Some(word) = read_word(&chars, &mut at) else {
            at += 1;
            continue;
        };
        if word != "mod" {
            continue;
        }
        let mut cursor = at;
        skip_whitespace(&chars, &mut cursor);
        if chars.get(cursor) == Some(&'$') {
            return true;
        }
        let Some(mut name) = read_word(&chars, &mut cursor) else {
            continue;
        };
        if name == "r" && chars.get(cursor) == Some(&'#') {
            cursor += 1;
            let Some(raw) = read_word(&chars, &mut cursor) else {
                continue;
            };
            name = raw;
        }
        skip_whitespace(&chars, &mut cursor);
        if chars.get(cursor) == Some(&';') {
            out.insert(name.trim_start_matches("r#").to_lowercase());
        }
    }
    false
}

/// The scopes around a position, innermost first, ending at the enclosing
/// module (an inline module's item list, or the file).
fn scope_chain(ancestors: impl Iterator<Item = SyntaxNode>) -> Vec<SyntaxNode> {
    let mut chain = Vec::new();
    for node in ancestors {
        if ast::StmtList::can_cast(node.kind()) {
            chain.push(node);
        } else if ast::ItemList::can_cast(node.kind()) || ast::SourceFile::can_cast(node.kind()) {
            chain.push(node);
            break;
        }
    }
    chain
}

fn items(scope: &SyntaxNode) -> impl Iterator<Item = ast::Item> {
    scope.children().filter_map(ast::Item::cast)
}

fn is_module_scope(node: &SyntaxNode) -> bool {
    ast::ItemList::can_cast(node.kind()) || ast::SourceFile::can_cast(node.kind())
}

/// An inner attribute (`#![..]`) that can configure items away or rewrite
/// them: any inner attribute below the file root (in an `impl`, a module or
/// a fn body, as in `impl C { #![cfg(any())] .. }`), or a non-inert one at the
/// file root.
fn inner_attribute_may_remove_items(node: &SyntaxNode) -> bool {
    let Some(attr) = ast::Attr::cast(node.clone()) else {
        return false;
    };
    if attr.excl_token().is_none() {
        return false;
    }
    let at_file_root = node
        .parent()
        .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()));
    !at_file_root
        || !attr
            .simple_name()
            .is_some_and(|name| INERT_ATTRIBUTES.contains(&name.as_str()))
}

/// Whether the `impl` at `node` sits directly in module scopes whose modules
/// all carry only inert attributes: a `#[cfg(..)]` module, or an `impl` in a
/// fn body or `const _` block, may be compiled away (or never run), leaving a
/// trait method of the name to answer the call.
fn enclosing_items_are_inert(node: &SyntaxNode) -> bool {
    node.ancestors().skip(1).all(|up| {
        if is_module_scope(&up) {
            true
        } else if ast::Module::can_cast(up.kind()) {
            attributes_are_inert(&up)
        } else {
            false
        }
    })
}

/// An item's attributes are all plain inert ones.
fn attributes_are_inert(node: &SyntaxNode) -> bool {
    node.children().filter_map(ast::Attr::cast).all(|attr| {
        attr.simple_name()
            .is_some_and(|name| INERT_ATTRIBUTES.contains(&name.as_str()))
    })
}

fn path_segments(path: &ast::Path) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    for (position, segment) in path.segments().enumerate() {
        // A leading `::`, a generic argument or a qualified self type is not
        // read.
        if segment.coloncolon_token().is_some() && position == 0 {
            return None;
        }
        let name = segment.name_ref()?;
        let text = segment.syntax().text().to_string();
        let text = text.trim();
        if text != name.text() {
            return None;
        }
        segments.push(name.text().trim_start_matches("r#").to_string());
    }
    (!segments.is_empty()).then_some(segments)
}

fn flatten_use(tree: &ast::UseTree, prefix: &[String], out: &mut Vec<Leaf>, unreadable: &mut bool) {
    let mut path = prefix.to_vec();
    if let Some(spelled) = tree.path() {
        match path_segments(&spelled) {
            Some(segments) => path.extend(segments),
            None => {
                *unreadable = true;
                return;
            }
        }
    } else if tree.coloncolon_token().is_some() {
        *unreadable = true;
        return;
    }
    if let Some(list) = tree.use_tree_list() {
        for inner in list.use_trees() {
            flatten_use(&inner, &path, out, unreadable);
        }
        return;
    }
    out.push(Leaf {
        path,
        glob: tree.star_token().is_some(),
        renamed: tree.rename().is_some(),
    });
}

/// The name a leaf binds, `None` for a glob or an underscore rename.
fn bound_name(leaf: &Leaf, tree_rename: Option<&str>) -> Option<String> {
    if leaf.glob {
        return None;
    }
    if let Some(name) = tree_rename {
        return Some(name.to_string());
    }
    let mut segments = leaf.path.iter().rev();
    let last = segments.next()?;
    if last == "self" {
        return segments.next().cloned();
    }
    Some(last.clone())
}

fn binders_in(scope: &SyntaxNode, name: &str) -> Binders {
    let mut found = Binders::default();
    for item in items(scope) {
        let node = item.syntax().clone();
        let spelled = |named: &dyn Fn() -> Option<ast::Name>| {
            named().is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
        };
        match &item {
            ast::Item::Struct(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Enum(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Union(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Trait(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::TypeAlias(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Module(it) if spelled(&|| it.name()) => found.modules.push(node),
            ast::Item::ExternCrate(it) => {
                let renamed = it.rename().and_then(|rename| rename.name());
                let bound = renamed
                    .map(|ident| ident.text().to_string())
                    .or_else(|| it.name_ref().map(|ident| ident.text().to_string()));
                if bound.is_some_and(|bound| bound.trim_start_matches("r#") == name) {
                    found.other += 1;
                }
            }
            ast::Item::Use(it) => {
                let Some(tree) = it.use_tree() else {
                    found.unreadable = true;
                    continue;
                };
                let mut leaves = Vec::new();
                let mut unreadable = false;
                flatten_use(&tree, &[], &mut leaves, &mut unreadable);
                if unreadable {
                    found.unreadable = true;
                    continue;
                }
                let mut binds_here = false;
                let mut leaf_renames = Vec::new();
                collect_renames(&tree, &mut leaf_renames);
                for (position, leaf) in leaves.into_iter().enumerate() {
                    if leaf.glob {
                        binds_here = true;
                        found.globs.push(leaf.path);
                        continue;
                    }
                    let rename = leaf_renames.get(position).and_then(Option::as_deref);
                    if bound_name(&leaf, rename).as_deref() == Some(name) {
                        binds_here = true;
                        found.imports.push(leaf);
                    }
                }
                if binds_here && !attributes_are_inert(it.syntax()) {
                    found.unreadable = true;
                }
            }
            _ => {}
        }
    }
    if found
        .decls
        .iter()
        .chain(&found.modules)
        .any(|node| !attributes_are_inert(node))
    {
        found.unreadable = true;
    }
    found
}

/// The rename each leaf of `tree` carries, in the order [`flatten_use`]
/// pushes the leaves.
fn collect_renames(tree: &ast::UseTree, out: &mut Vec<Option<String>>) {
    if let Some(list) = tree.use_tree_list() {
        for inner in list.use_trees() {
            collect_renames(&inner, out);
        }
        return;
    }
    out.push(
        tree.rename()
            .and_then(|rename| rename.name())
            .map(|ident| ident.text().trim_start_matches("r#").to_string()),
    );
}

/// The reading of the type name `name` in the innermost scope of `chain`
/// that binds it. A module scope ends the chain, so its reading depends on
/// that scope alone and is read once per file.
fn resolve_name(context: &Context, chain: &[SyntaxNode], name: &str, depth: usize) -> Reading {
    if depth > MAX_DEPTH {
        return Reading::Elsewhere;
    }
    for (at, scope) in chain.iter().enumerate() {
        if is_module_scope(scope) {
            return context.facts.module_reading(scope, name, depth, || {
                resolve_in_scope(context, chain, at, name, depth).unwrap_or(Reading::Elsewhere)
            });
        }
        if let Some(reading) = resolve_in_scope(context, chain, at, name, depth) {
            return reading;
        }
    }
    Reading::Elsewhere
}

/// The reading of `name` in the scope `chain[at]`, `None` when the scope
/// binds nothing of the name.
fn resolve_in_scope(
    context: &Context,
    chain: &[SyntaxNode],
    at: usize,
    name: &str,
    depth: usize,
) -> Option<Reading> {
    let scope = chain.get(at)?;
    let found = binders_in(scope, name);
    if found.unreadable {
        return Some(Reading::Elsewhere);
    }
    match found.count() {
        0 if found.globs.is_empty() => return None,
        0 => {
            let from = chain.get(at..).unwrap_or_default();
            return Some(
                found
                    .globs
                    .iter()
                    .map(|glob| glob_declared_type(from, glob, name))
                    .find(|reading| matches!(reading, Reading::TestFile(_)))
                    .unwrap_or(Reading::Elsewhere),
            );
        }
        1 => {}
        _ => return Some(Reading::Elsewhere),
    }
    if let Some(decl) = found.decls.first() {
        return Some(classify_declaration(decl));
    }
    if let Some(leaf) = found.imports.first() {
        if leaf.renamed {
            return Some(Reading::Elsewhere);
        }
        return Some(resolve_path(
            context,
            chain.get(at..).unwrap_or_default(),
            &leaf.path,
            depth + 1,
        ));
    }
    Some(Reading::Elsewhere)
}

fn declared_name(item: &ast::Item) -> Option<String> {
    let name = match item {
        ast::Item::Struct(it) => it.name(),
        ast::Item::Enum(it) => it.name(),
        ast::Item::Union(it) => it.name(),
        ast::Item::Trait(it) => it.name(),
        _ => None,
    }?;
    Some(name.text().trim_start_matches("r#").to_string())
}

/// A declaration node of a type-namespace item.
fn classify_declaration(decl: &SyntaxNode) -> Reading {
    if !attributes_are_inert(decl) {
        return Reading::Elsewhere;
    }
    let Some(item) = ast::Item::cast(decl.clone()) else {
        return Reading::Elsewhere;
    };
    match item {
        ast::Item::Struct(_) | ast::Item::Enum(_) | ast::Item::Union(_) | ast::Item::Trait(_) => {
            let Some(name) = declared_name(&item) else {
                return Reading::Elsewhere;
            };
            Reading::TestFile(Rival {
                name,
                scope: decl.parent().map(|parent| parent.text_range()),
                adt: !matches!(item, ast::Item::Trait(_)),
            })
        }
        _ => Reading::Elsewhere,
    }
}

/// The reading of a spelled path from the scopes in `chain`.
fn resolve_path(context: &Context, chain: &[SyntaxNode], path: &[String], depth: usize) -> Reading {
    if depth > MAX_DEPTH {
        return Reading::Elsewhere;
    }
    let Some((last, module)) = path.split_last() else {
        return Reading::Elsewhere;
    };
    if module.is_empty() {
        if matches!(last.as_str(), "crate" | "self" | "super") {
            return Reading::Elsewhere;
        }
        return resolve_name(context, chain, last, depth);
    }
    let Some(scope) = resolve_module(chain, module) else {
        return Reading::Elsewhere;
    };
    declared_in(&scope, last)
}

/// The reading of `name` as an item of module `scope` itself.
fn declared_in(scope: &SyntaxNode, name: &str) -> Reading {
    let found = binders_in(scope, name);
    match (found.unreadable, found.count(), found.decls.first()) {
        (false, 1, Some(decl)) => classify_declaration(decl),
        _ => Reading::Elsewhere,
    }
}

/// The module scope a module path names from the scopes in `chain`: an
/// inline module, never a file-backed one.
fn resolve_module(chain: &[SyntaxNode], path: &[String]) -> Option<SyntaxNode> {
    let mut scope;
    let mut rest = path;
    match rest.first()?.as_str() {
        // `crate::` is not read: the same file text can be compiled under
        // another root (`mod x;`, `#[path]` from `src/`, `include!`), where
        // `crate::` names that root.
        "crate" => return None,
        "self" | "super" => {
            scope = chain.last()?.clone();
            while let Some(first) = rest.first() {
                match first.as_str() {
                    "self" => {}
                    "super" => scope = parent_module_scope(&scope)?,
                    _ => break,
                }
                rest = rest.get(1..)?;
            }
        }
        first => {
            scope = lexical_module(chain, first)?;
            rest = rest.get(1..)?;
        }
    }
    for segment in rest {
        scope = child_module(&scope, segment)?;
    }
    Some(scope)
}

fn parent_module_scope(scope: &SyntaxNode) -> Option<SyntaxNode> {
    scope.ancestors().skip(1).find(is_module_scope)
}

/// The inline module `name` that the innermost binding scope of `chain`
/// declares.
fn lexical_module(chain: &[SyntaxNode], name: &str) -> Option<SyntaxNode> {
    for scope in chain {
        let found = binders_in(scope, name);
        if found.unreadable {
            return None;
        }
        if found.count() == 0 {
            if found.globs.is_empty() {
                continue;
            }
            return None;
        }
        return module_item_scope(&found);
    }
    None
}

fn child_module(scope: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    let found = binders_in(scope, name);
    if found.unreadable {
        return None;
    }
    module_item_scope(&found)
}

/// The item list of the one module a scope binds a name to.
fn module_item_scope(found: &Binders) -> Option<SyntaxNode> {
    if found.count() != 1 {
        return None;
    }
    let module = ast::Module::cast(found.modules.first()?.clone())?;
    module.item_list().map(|list| list.syntax().clone())
}

/// The type `name` that a glob of `path` from the scopes in `chain` imports
/// from an inline module of the file: the module is read from the file, and
/// the declaration is visible to the glob (an ancestor module sees every
/// item; any other module only its `pub` ones).
fn glob_declared_type(chain: &[SyntaxNode], path: &[String], name: &str) -> Reading {
    let Some(module) = resolve_module(chain, path) else {
        return Reading::Elsewhere;
    };
    let found = binders_in(&module, name);
    if found.unreadable || found.count() != 1 {
        return Reading::Elsewhere;
    }
    let Some(decl) = found.decls.first() else {
        return Reading::Elsewhere;
    };
    let Some(importer) = chain.last() else {
        return Reading::Elsewhere;
    };
    let sees_everything = importer.ancestors().any(|ancestor| ancestor == module);
    // Only a plain `pub` item is visible through a glob from another module;
    // `pub(crate)`, `pub(self)`, `pub(super)` and `pub(in ..)` are not read,
    // whichever module the glob sits in.
    let visibility = ast::Item::cast(decl.clone()).and_then(|item| match item {
        ast::Item::Struct(it) => Some(it.visibility()),
        ast::Item::Enum(it) => Some(it.visibility()),
        ast::Item::Union(it) => Some(it.visibility()),
        _ => None,
    });
    let visible = match visibility {
        None => false,
        Some(None) => sees_everything,
        Some(Some(visibility)) => visibility.syntax().text() == "pub",
    };
    if visible {
        classify_declaration(decl)
    } else {
        Reading::Elsewhere
    }
}
