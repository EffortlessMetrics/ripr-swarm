//! Whether a test's qualified call `Type::name(..)` runs a type its own file
//! declares rather than the changed crate type (#19619).
//!
//! A test file may declare a type of the owner's type name (`mod other { pub
//! struct C; impl C { pub fn check(..) } }`) and bring it into the test's
//! scope (`use other::C;`). Its call `C::check(..)` then runs the test-file
//! type, so it is no evidence about the crate's `C::check`. The reading is
//! lexical and withhold-only, mirroring the free-function rival readings in
//! the parent module (RIPR-SPEC-0197):
//!
//! - every spelled call of the owner's name in the test is `Type::name(..)`
//!   with the owner's bare type name as the whole qualifier (a method call, a
//!   bare call, a longer path or an unreadable qualifier leaves the credit);
//! - at each call, the innermost scope that binds the type name settles it:
//!   the blocks around the call, then the enclosing module. A declaration
//!   (`struct`, `enum`, `union`, `trait`, or a `type` alias that reads to
//!   one), an explicit `use` that reads to one, or, when the scope binds the
//!   name no other way, a glob of an inline module of the file that declares
//!   it, binds the test-file type. An explicit binding beats a glob, and a
//!   declaration beats both;
//! - anything else keeps the credit: a path that leaves the file, an
//!   out-of-line module, a renaming import, a second binding of the name, a
//!   glob the reader cannot read, an attribute other than a plain inert one
//!   on a binding item or on a module it passes through, a macro definition
//!   or item-position macro in the file, an `include!`, or a `#[path]`;
//! - the credit is withheld only on positive evidence that the test-file
//!   type's function cannot run crate code: the file holds exactly one
//!   inherent `impl <Type>` method of the owner's name for the bound type
//!   (no trait impl of the type defining the name, no impl of it elsewhere or
//!   with generics, no impl through an alias or rename, no out-of-line
//!   module), and that method's body holds no call, method call, macro
//!   invocation, `?`, `.await` or `::` path. A rival that forwards to the
//!   crate keeps the credit;
//! - the test fn's masked text must hold exactly as many `use` keywords and
//!   declarations of the type name as the syntax walk saw (a `use` inside a
//!   macro argument is invisible to the walk), or the reader stands down;
//! - the per-file facts (functions, impls, call-free bodies, module
//!   readings) are built once per file and run, behind a textual prefilter.

use super::{
    call_site_offsets, has_path_attribute, integration_test_root, source_may_splice_items,
};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange, TextSize,
    ast::{self, HasGenericParams, HasName, HasVisibility},
};
use std::collections::{BTreeSet, HashMap};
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
    /// `crate::` names this file's root (an integration-test crate root).
    crate_is_file_root: bool,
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
    /// The body holds no call, method call, macro invocation, `?`, `.await`
    /// or `::` path, so it cannot run code of another crate.
    call_free: bool,
    inert: bool,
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

/// Everything read from one test file, built once per file and run (#19619).
/// Holds ranges and strings only, so the memo can be shared across workers.
pub(in crate::analysis::classify) struct FileFacts {
    /// No spliced item, `#[path]`, out-of-line module or unaccounted `impl`
    /// keyword: the reader's picture of the file's items is complete.
    eligible: bool,
    functions: HashMap<String, Vec<FnFact>>,
    impls: Vec<ImplFact>,
    /// Names a `type` alias or a `use ... as` rename binds.
    rebound_names: BTreeSet<String>,
    readings: Mutex<HashMap<(TextRange, String, usize), Reading>>,
    declares: Mutex<HashMap<String, bool>>,
    rivals: Mutex<HashMap<RivalKey, bool>>,
}

impl FileFacts {
    fn ineligible() -> Self {
        Self {
            eligible: false,
            functions: HashMap::new(),
            impls: Vec::new(),
            rebound_names: BTreeSet::new(),
            readings: Mutex::default(),
            declares: Mutex::default(),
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
                facts.impls.push(impl_fact(&item));
            } else if ast::ImplTraitType::can_cast(node.kind()) {
                impl_like += 1;
            } else if let Some(alias) = ast::TypeAlias::cast(node.clone()) {
                if let Some(name) = alias.name() {
                    facts
                        .rebound_names
                        .insert(name.text().trim_start_matches("r#").to_string());
                }
            } else if let Some(rename) = ast::Rename::cast(node.clone())
                && let Some(name) = rename.name()
            {
                facts
                    .rebound_names
                    .insert(name.text().trim_start_matches("r#").to_string());
            }
        }
        facts.eligible = !out_of_line_module && count_words(masked, "impl") == impl_like;
        facts
    }

    /// Whether the file's masked text declares a type word named `name`.
    fn declares_type(&self, name: &str, compute: impl FnOnce() -> bool) -> bool {
        if let Ok(cache) = self.declares.lock()
            && let Some(found) = cache.get(name)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.declares.lock() {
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

    /// Positive evidence that `rival.name::owner(..)` runs a method the
    /// test file defines whose body cannot reach crate code: exactly one
    /// inherent method named `owner` among the impls of the type, all
    /// readable, no trait impl of the type defining the name, and a body with
    /// no call of any kind. An impl of the same spelled name in another scope
    /// is read to the type it names; one that reads to a different test-file
    /// type is not the rival's.
    fn rival_cannot_run_crate_code(&self, context: &Context, rival: &Rival, owner: &str) -> bool {
        if !rival.adt {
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
        let mut methods = Vec::new();
        for item in &self.impls {
            let Some(last) = item.self_last.as_deref() else {
                continue;
            };
            if last != rival.name {
                // An impl of a name that an alias or rename binds may be an
                // impl of the type under another spelling.
                if !item.trait_impl && self.rebound_names.contains(last) {
                    match impl_reading(context, item.range, last) {
                        Reading::TestFile(other) if other != *rival => {}
                        _ => return false,
                    }
                }
                continue;
            }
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
            if item.trait_impl {
                return false;
            }
            if !item.inert || item.has_macro_item {
                return false;
            }
            methods.extend(
                item.functions
                    .iter()
                    .filter(|function| function.name == owner),
            );
        }
        matches!(methods.as_slice(), [only] if only.call_free && only.inert)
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

fn impl_fact(item: &ast::Impl) -> ImplFact {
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
                    let (Some(name), Some(body)) = (function.name(), function.body()) else {
                        continue;
                    };
                    functions.push(ImplFn {
                        name: name.text().trim_start_matches("r#").to_string(),
                        call_free: body_is_call_free(body.syntax()),
                        inert: attributes_are_inert(function.syntax()),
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
        inert: attributes_are_inert(item.syntax()),
        has_macro_item,
        functions,
    }
}

/// A body of literals, parameters, operators and control flow only: no call,
/// method call, macro invocation, `?`, `.await`, `::` or unparsed syntax.
fn body_is_call_free(body: &SyntaxNode) -> bool {
    body.descendants_with_tokens().all(|element| {
        !matches!(
            element.kind(),
            SyntaxKind::CALL_EXPR
                | SyntaxKind::METHOD_CALL_EXPR
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::MACRO_EXPR
                | SyntaxKind::MACRO_STMTS
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::AWAIT_EXPR
                | SyntaxKind::COLON2
                | SyntaxKind::ERROR
        )
    })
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

/// Whether `body` spells `type_name::owner` anywhere (a cheap prefilter).
fn body_names_qualified_owner(body: &str, type_name: &str, owner: &str) -> bool {
    body.match_indices(owner).any(|(at, _)| {
        body.get(..at)
            .and_then(|head| head.strip_suffix("::"))
            .and_then(|head| head.strip_suffix(type_name))
            .is_some_and(|before| !before.ends_with(is_ident_char))
    })
}

/// Whether every call of `owner`'s name in `test` is `impl_type::name(..)`,
/// each such qualifier reads to a type the test's own file declares, and
/// that type's method of the name cannot run crate code. `true` withholds
/// the owner; anything not read keeps the credit.
pub(in crate::analysis) fn qualified_calls_bind_test_file_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
) -> bool {
    let type_name = impl_type.trim_start_matches("r#");
    if test.file == owner.file
        || test.generated.is_some()
        || !body_names_qualified_owner(&test.body, type_name, &owner.name)
    {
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
    if !facts.eligible || !facts.declares_type(type_name, || declares_type_word(masked, type_name))
    {
        return false;
    }
    let sites = call_site_offsets(&test.body, &owner.name, true);
    if sites.is_empty()
        || sites.iter().any(|(qualifier, is_method, _)| {
            *is_method
                || !qualifier.as_deref().is_some_and(|segments| {
                    matches!(segments, [only] if only.trim_start_matches("r#") == type_name)
                })
        })
    {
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
        .filter(|node| ast::Fn::cast(node.clone()).is_some())
    else {
        return false;
    };
    let range = usize::from(function.range.start())..usize::from(function.range.end());
    let (Some(text), Some(masked_fn)) = (source.get(range.clone()), masked.get(range)) else {
        return false;
    };
    // A `use` or a declaration of the type name that the syntax-tree walk did
    // not account for (inside a macro token tree, say) may rebind the name.
    let uses_seen = function_node
        .descendants()
        .filter(|node| ast::Use::can_cast(node.kind()))
        .count();
    let declarations_seen = function_node
        .descendants()
        .filter(|node| declares_type_named(node, type_name))
        .count();
    if count_words(masked_fn, "use") != uses_seen
        || count_declaration_words(masked_fn, type_name) != declarations_seen
    {
        return false;
    }
    let Some(body_at) = text.find(test.body.as_ref() as &str) else {
        return false;
    };
    let Some(base) = TextSize::try_from(body_at)
        .ok()
        .map(|at| function.range.start() + at)
    else {
        return false;
    };
    let context = Context {
        root: tree.syntax().clone(),
        crate_is_file_root: integration_test_root(index, &test.file),
        facts: &facts,
    };
    sites.iter().all(|(_, _, offset)| {
        let Some(at) = TextSize::try_from(*offset).ok().map(|at| base + at) else {
            return false;
        };
        let Some(token) = tree.syntax().token_at_offset(at).right_biased() else {
            return false;
        };
        if token.text().trim_start_matches("r#") != owner.name {
            return false;
        }
        let chain = scope_chain(token.parent_ancestors());
        match resolve_name(&context, &chain, type_name, 0) {
            Reading::TestFile(rival) => {
                facts.rival_cannot_run_crate_code(&context, &rival, &owner.name)
            }
            Reading::Elsewhere => false,
        }
    })
}

/// Whether `node` is an item declaring a type-namespace name `name`.
fn declares_type_named(node: &SyntaxNode, name: &str) -> bool {
    let spelled = |named: Option<ast::Name>| {
        named.is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
    };
    match ast::Item::cast(node.clone()) {
        Some(ast::Item::Struct(it)) => spelled(it.name()),
        Some(ast::Item::Enum(it)) => spelled(it.name()),
        Some(ast::Item::Union(it)) => spelled(it.name()),
        Some(ast::Item::Trait(it)) => spelled(it.name()),
        Some(ast::Item::TypeAlias(it)) => spelled(it.name()),
        Some(ast::Item::Module(it)) => spelled(it.name()),
        _ => false,
    }
}

/// Whether masked `text` holds `struct`, `enum`, `union`, `type` or `trait`
/// followed by `name` as a whole word.
fn declares_type_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let after = text.get(at + name.len()..).unwrap_or_default();
        if after.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
            return false;
        }
        let before = text.get(..at).unwrap_or_default().trim_end();
        let word_start = before
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |at| at + 1);
        matches!(
            before.get(word_start..),
            Some("struct" | "enum" | "union" | "type" | "trait")
        )
    })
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
                    .map(|glob| glob_declared_type(context, from, glob, name))
                    .find(|reading| matches!(reading, Reading::TestFile(_)))
                    .unwrap_or(Reading::Elsewhere),
            );
        }
        1 => {}
        _ => return Some(Reading::Elsewhere),
    }
    if let Some(decl) = found.decls.first() {
        return Some(classify_declaration(context, decl, depth));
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
fn classify_declaration(context: &Context, decl: &SyntaxNode, depth: usize) -> Reading {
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
        ast::Item::TypeAlias(alias) => {
            if alias.syntax().children().any(|child| {
                ast::GenericParamList::can_cast(child.kind())
                    || ast::WhereClause::can_cast(child.kind())
            }) {
                return Reading::Elsewhere;
            }
            let Some(ast::Type::PathType(target)) = alias.ty() else {
                return Reading::Elsewhere;
            };
            let Some(segments) = target.path().and_then(|path| path_segments(&path)) else {
                return Reading::Elsewhere;
            };
            let chain = scope_chain(decl.ancestors().skip(1));
            resolve_path(context, &chain, &segments, depth + 1)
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
    let Some(scope) = resolve_module(context, chain, module) else {
        return Reading::Elsewhere;
    };
    declared_in(context, &scope, last, depth)
}

/// The reading of `name` as an item of module `scope` itself.
fn declared_in(context: &Context, scope: &SyntaxNode, name: &str, depth: usize) -> Reading {
    let found = binders_in(scope, name);
    match (found.unreadable, found.count(), found.decls.first()) {
        (false, 1, Some(decl)) => classify_declaration(context, decl, depth),
        _ => Reading::Elsewhere,
    }
}

/// The module scope a module path names from the scopes in `chain`: an
/// inline module, never a file-backed one.
fn resolve_module(context: &Context, chain: &[SyntaxNode], path: &[String]) -> Option<SyntaxNode> {
    let mut scope;
    let mut rest = path;
    match rest.first()?.as_str() {
        "crate" => {
            if !context.crate_is_file_root {
                return None;
            }
            scope = context.root.clone();
            rest = rest.get(1..)?;
        }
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
fn glob_declared_type(
    context: &Context,
    chain: &[SyntaxNode],
    path: &[String],
    name: &str,
) -> Reading {
    let Some(module) = resolve_module(context, chain, path) else {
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
    let visible = sees_everything
        || ast::Item::cast(decl.clone()).is_some_and(|item| match item {
            ast::Item::Struct(it) => it.visibility().is_some(),
            ast::Item::Enum(it) => it.visibility().is_some(),
            ast::Item::Union(it) => it.visibility().is_some(),
            ast::Item::Trait(it) => it.visibility().is_some(),
            _ => false,
        });
    if visible {
        classify_declaration(context, decl, 0)
    } else {
        Reading::Elsewhere
    }
}
