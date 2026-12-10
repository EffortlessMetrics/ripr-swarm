//! Reach through a generic entry's trait dispatch (#16041).
//!
//! itoa's tests call `Buffer::new().format(0u128)`. `format<I: Integer>`
//! calls `i.write(..)`, a method of the sealed supertrait, so which `write`
//! runs is fixed by the argument's type, not by any name the test spells. The
//! `u128` impl then calls `Unsigned::fmt(self, buf)`, which runs
//! `impl Unsigned for u128`, and that calls the private helpers. The
//! name-only helper chain cannot follow either dispatch, so every one of those
//! owners read `no_static_path` although the tests run them.
//!
//! This reader follows exactly that shape, from each test forward, and
//! records which indexed functions it runs:
//!
//! - the test calls a workspace function whose name no other indexed function
//!   has (a free function, or an inherent method on a receiver the shared
//!   receiver rules bind to its type), and the argument at a generic
//!   parameter's position has a type the test writes down: a suffixed
//!   literal (`0u128`) or a primitive's `MIN`/`MAX`;
//! - the parameter's type is the bare type parameter (`i: I`, `&I`,
//!   `&mut I`), the body never rebinds the parameter, and the body calls a
//!   method on it (`i.write(..)`). The method must be declared by exactly one
//!   trait of the bound's supertrait closure, every trait in that closure is
//!   one workspace declaration (or a marker trait with no methods), and no
//!   other workspace trait declares a method of that name;
//! - `<T as Trait>::method` is the one impl of that trait for that type that
//!   the workspace spells, either an indexed impl or a `macro_rules!` impl
//!   whose invocation binds every metavariable as a plain identifier. Two
//!   spellings, a `cfg` on the impl, or an unread macro that may implement the
//!   trait for the type refuse (a workspace macro defined in another file is
//!   read by its identifiers; an item-position call of a macro no workspace
//!   file defines refuses every type it names);
//! - inside such an impl, `Trait::method(self, ..)` dispatches again on the
//!   same type, and a bare call of a free function no other indexed function
//!   shares, in the same package, is followed.
//!
//! The argument is read only where the test runs it: not in a nested item, a
//! closure, an unpolled `async` block or a branch a literal `if false` or
//! `if true` never takes. A free entry's
//! call must be the bare name, not one the test file imports from a crate
//! outside the workspace or a local binding that shadows it; a name a glob import may bring in stays unread (a
//! named limitation). A method entry's receiver gate answers for the whole
//! test, so the test must hold exactly one call of that name.
//!
//! The walk is bounded by [`MAX_DISPATCH_STEPS`]. Anything it cannot read
//! stops that branch; nothing here refuses a relation another rule grants.
//! The reach it records establishes reach only: the classifier abstains on
//! propagation for an owner reached this way, because no hop is shown to hand
//! the owner's result to the value the test asserts.

use crate::analysis::facts::{FunctionContainer, FunctionSourceRole, FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{
    self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName, HasTypeBounds,
};
use ra_ap_syntax::{AstNode, SyntaxNode};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The most functions and impl methods one test's walk visits past its entry.
const MAX_DISPATCH_STEPS: usize = 6;

/// Supertraits that declare no method, so they add nothing a method call on
/// the type parameter could resolve to.
const MARKER_TRAITS: [&str; 5] = ["Copy", "Send", "Sync", "Sized", "Unpin"];

const INTEGER_TYPES: [&str; 12] = [
    "i128", "isize", "i16", "i32", "i64", "i8", "u128", "usize", "u16", "u32", "u64", "u8",
];

/// An indexed function's identity: file, first line and name.
type FunctionKey = (PathBuf, usize, String);

/// Per index: the indexed functions each test reaches through a generic
/// entry's trait dispatch, as test positions in [`RustIndex::tests`].
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct GenericDispatchReach {
    reached: BTreeMap<FunctionKey, Vec<usize>>,
}

impl GenericDispatchReach {
    pub(in crate::analysis) fn build(index: &RustIndex, workspace_complete: bool) -> Self {
        let mut reach = Self::default();
        // Name uniqueness is the identity of every free hop and of the entry.
        if !workspace_complete {
            return reach;
        }
        let Some(model) = Model::build(index) else {
            return reach;
        };
        if model.entries.is_empty() {
            return reach;
        }
        for (position, test) in index.tests().iter().enumerate() {
            for key in model.reached_by(test, index) {
                reach.reached.entry(key).or_default().push(position);
            }
        }
        reach
    }

    /// Positions of the tests that reach `owner` through a generic entry.
    pub(in crate::analysis) fn tests_reaching(&self, owner: &FunctionSummary) -> &[usize] {
        self.reached.get(&key_of(owner)).map_or(&[], Vec::as_slice)
    }
}

fn key_of(function: &FunctionSummary) -> FunctionKey {
    (
        function.file.clone(),
        function.start_line,
        function.name.clone(),
    )
}

/// One workspace `trait` declaration.
struct TraitDecl {
    /// Supertrait names, or `None` when a bound is not a plain path.
    supertraits: Option<Vec<String>>,
    methods: BTreeSet<String>,
    generic: bool,
}

/// One method body of an `impl Trait for Type` block.
struct ImplMethod {
    trait_name: String,
    self_ty: String,
    method: String,
    /// The whole `fn` item text.
    text: String,
    /// The indexed function, when the impl is not spelled by a macro.
    indexed: Option<FunctionKey>,
    file: PathBuf,
    usable: bool,
}

/// A generic function whose body calls a trait method on a parameter typed
/// by a type parameter.
struct Entry {
    name: String,
    /// The impl self type of an inherent method entry; `None` for a free one.
    self_ty: Option<String>,
    /// The parameter's position among the non-`self` parameters.
    position: usize,
    trait_name: String,
    method: String,
}

/// Stands for every trait in an opaque impl whose definition is unread; no
/// identifier can spell it.
const ANY_TRAIT: &str = "*";

/// Whether a macro call sits where an item can: a file or module body.
fn is_item_position(call: &ast::MacroCall) -> bool {
    call.syntax().parent().is_some_and(|parent| {
        ast::SourceFile::can_cast(parent.kind())
            || ast::ItemList::can_cast(parent.kind())
            || ast::MacroItems::can_cast(parent.kind())
    })
}

struct Model {
    /// How many indexed functions carry each name: a hop or entry is bound by
    /// a name only when it is the one function of that name.
    name_counts: BTreeMap<String, usize>,
    traits: BTreeMap<String, Vec<TraitDecl>>,
    impls: Vec<ImplMethod>,
    /// Trait and type identifiers an unread `macro_rules!` call may pair in
    /// an impl it spells: (identifiers of the definition, of the call).
    opaque_impls: Vec<(BTreeSet<String>, BTreeSet<String>)>,
    entries: Vec<Entry>,
}

impl Model {
    fn build(index: &RustIndex) -> Option<Self> {
        let is_candidate_entry = |function: &FunctionSummary| {
            function.source_role == FunctionSourceRole::Production
                && matches!(
                    function.item.container,
                    FunctionContainer::Free | FunctionContainer::Inherent { .. }
                )
                && function
                    .body
                    .split('{')
                    .next()
                    .is_some_and(|signature| signature.contains('<'))
        };
        // Most workspaces have no generic entry: skip the parse of every file.
        if !index.functions().iter().any(is_candidate_entry) {
            return None;
        }
        let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
        for function in index.functions().iter() {
            *name_counts.entry(function.name.clone()).or_default() += 1;
        }
        let mut model = Model {
            name_counts,
            traits: BTreeMap::new(),
            impls: Vec::new(),
            opaque_impls: Vec::new(),
            entries: Vec::new(),
        };
        let mut macro_rules: BTreeMap<String, usize> = BTreeMap::new();
        let mut macro_idents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut parsed: Vec<(PathBuf, SyntaxNode)> = Vec::new();
        for (path, facts) in index.files().iter() {
            // An unparsable file may declare a trait or impl this model
            // would miss, so the whole reading refuses.
            let parse = parse_clean_source_file(&facts.source)?;
            let root = parse.tree().syntax().clone();
            for node in root.descendants() {
                if let Some(item) = ast::Trait::cast(node.clone()) {
                    let name = item.name()?.text().to_string();
                    model
                        .traits
                        .entry(name)
                        .or_default()
                        .push(trait_decl(&item));
                } else if let Some(rules) = ast::MacroRules::cast(node.clone()) {
                    let name = rules.name()?.text().to_string();
                    macro_idents
                        .entry(name.clone())
                        .or_default()
                        .extend(idents(rules.syntax()));
                    *macro_rules.entry(name).or_default() += 1;
                }
            }
            parsed.push((path.to_path_buf(), root));
        }
        for (path, root) in &parsed {
            model.read_macro_impls(path, root, &macro_rules, &macro_idents);
        }
        for function in index.functions().iter() {
            if let FunctionContainer::TraitImpl {
                trait_path,
                self_ty,
            } = &function.item.container
            {
                model.impls.push(ImplMethod {
                    trait_name: last_segment(trait_path),
                    self_ty: self_ty.trim().to_string(),
                    method: function.name.clone(),
                    text: function.body.to_string(),
                    indexed: Some(key_of(function)),
                    file: function.file.clone(),
                    usable: function.source_role == FunctionSourceRole::Production
                        && !has_cfg(function.attrs.iter().chain(&function.impl_attrs)),
                });
            }
        }
        let entries: Vec<Entry> = index
            .functions()
            .iter()
            .filter(|function| is_candidate_entry(function))
            .filter(|function| model.is_unique_name(&function.name))
            .filter_map(|function| model.entry(function))
            .collect();
        model.entries = entries;
        Some(model)
    }

    /// Reads the impls that item-position calls of a same-file
    /// `macro_rules!` spell, when every metavariable is a plain identifier.
    fn read_macro_impls(
        &mut self,
        path: &std::path::Path,
        root: &SyntaxNode,
        definitions: &BTreeMap<String, usize>,
        workspace_definitions: &BTreeMap<String, BTreeSet<String>>,
    ) {
        let rules: Vec<ast::MacroRules> = root
            .descendants()
            .filter_map(ast::MacroRules::cast)
            .collect();
        for call in root.descendants().filter_map(ast::MacroCall::cast) {
            let Some(arguments) = call.token_tree() else {
                continue;
            };
            let call_idents = idents(arguments.syntax());
            let Some(macro_path) = call.path() else {
                continue;
            };
            // A path-qualified macro (`dep::impls!(..)`) is no `macro_rules!`
            // this reading resolves; in item position it may implement any
            // trait for a type its call names.
            if macro_path.qualifier().is_some() {
                if is_item_position(&call) {
                    self.opaque_impls
                        .push((BTreeSet::from([ANY_TRAIT.to_string()]), call_idents));
                }
                continue;
            }
            let Some(name) = macro_path
                .segment()
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string())
            else {
                continue;
            };
            let same_file = rules.iter().find(|rule| {
                rule.name()
                    .is_some_and(|rule_name| rule_name.text() == name.as_str())
            });
            let expansion = same_file
                .filter(|_| definitions.get(&name) == Some(&1))
                .filter(|rule| {
                    rule.syntax().text_range().end() <= call.syntax().text_range().start()
                })
                .and_then(|rule| expand_flat_ident_macro(rule, &arguments));
            match expansion.as_deref().and_then(parse_clean_source_file) {
                Some(parse) => {
                    // The expansion runs only where the call and the
                    // definition do: a `cfg` on either, or on a module that
                    // holds either, makes every impl it spells unusable.
                    let gated = item_is_cfg_gated(call.syntax())
                        || same_file.is_some_and(|rule| item_is_cfg_gated(rule.syntax()));
                    for item in parse
                        .tree()
                        .syntax()
                        .descendants()
                        .filter_map(ast::Impl::cast)
                    {
                        self.push_spelled_impl(&item, path, gated);
                    }
                }
                None => {
                    // An unread call of a definition that spells an impl may
                    // implement any trait it names for any type it is handed.
                    // A definition in another workspace file (`#[macro_use]`)
                    // is read by its identifiers like a same-file one. An
                    // item-position call of a macro the workspace does not
                    // define (another crate's) may implement any trait, so it
                    // refuses every type its call names.
                    let definition_idents = match same_file {
                        Some(rule) => Some(idents(rule.syntax())),
                        None => workspace_definitions.get(&name).cloned(),
                    };
                    match definition_idents {
                        Some(definition) if definition.contains("impl") => {
                            self.opaque_impls.push((definition, call_idents));
                        }
                        Some(_) => {}
                        None if is_item_position(&call) => {
                            self.opaque_impls
                                .push((BTreeSet::from([ANY_TRAIT.to_string()]), call_idents));
                        }
                        None => {}
                    }
                }
            }
        }
    }

    fn push_spelled_impl(&mut self, item: &ast::Impl, path: &std::path::Path, gated: bool) {
        let (Some(trait_ty), Some(self_ty), Some(items)) =
            (item.trait_(), item.self_ty(), item.assoc_item_list())
        else {
            return;
        };
        // The transcribed impl, a module it sits in and each method carry
        // their own gates: read them the same way as the call's.
        let usable = !gated && !item_is_cfg_gated(item.syntax());
        for function in items.assoc_items().filter_map(|assoc| match assoc {
            ast::AssocItem::Fn(function) => Some(function),
            _ => None,
        }) {
            let Some(method) = function.name() else {
                continue;
            };
            self.impls.push(ImplMethod {
                trait_name: last_segment(&trait_ty.syntax().text().to_string()),
                self_ty: self_ty.syntax().text().to_string().trim().to_string(),
                method: method.text().to_string(),
                text: function.syntax().text().to_string(),
                indexed: None,
                file: path.to_path_buf(),
                usable: usable && !item_is_cfg_gated(function.syntax()),
            });
        }
    }

    fn is_unique_name(&self, name: &str) -> bool {
        self.name_counts.get(name) == Some(&1)
    }

    /// The one workspace trait named `name`, when it is not generic.
    fn sole_trait(&self, name: &str) -> Option<&TraitDecl> {
        match self.traits.get(name).map(Vec::as_slice) {
            Some([decl]) if !decl.generic => Some(decl),
            _ => None,
        }
    }

    /// The one trait of `bounds`' supertrait closure that declares `method`,
    /// when every trait in it is read and no other workspace trait declares
    /// a method of that name.
    fn resolve_bound_method(&self, bounds: &[String], method: &str) -> Option<String> {
        let mut pending: Vec<String> = bounds.to_vec();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut declaring: Vec<String> = Vec::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name.clone()) || MARKER_TRAITS.contains(&name.as_str()) {
                continue;
            }
            let decl = self.sole_trait(&name)?;
            if decl.methods.contains(method) {
                declaring.push(name.clone());
            }
            pending.extend(decl.supertraits.clone()?);
        }
        let [only] = declaring.as_slice() else {
            return None;
        };
        let declared_elsewhere = self.traits.iter().any(|(name, decls)| {
            name != only && decls.iter().any(|decl| decl.methods.contains(method))
        });
        (!declared_elsewhere).then(|| only.clone())
    }

    /// The generic dispatch `function` makes, if it is an entry.
    fn entry(&self, function: &FunctionSummary) -> Option<Entry> {
        let self_ty = match &function.item.container {
            FunctionContainer::Free => None,
            FunctionContainer::Inherent { self_ty } => Some(
                super::helper_transfer::impl_self_type(function).unwrap_or_else(|| self_ty.clone()),
            ),
            _ => return None,
        };
        let parse = parse_clean_source_file(&function.body)?;
        let item = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let generics = type_param_bounds(&item)?;
        let body = item.body()?;
        let params = item.param_list()?;
        for (position, param) in params.params().enumerate() {
            let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                continue;
            };
            let Some(binding) = pattern.name().map(|name| name.text().to_string()) else {
                continue;
            };
            let Some(bounds) = param
                .ty()
                .and_then(|ty| bare_type_param(&ty))
                .and_then(|ty| generics.get(&ty))
            else {
                continue;
            };
            if binds_name(body.syntax(), &binding) {
                continue;
            }
            for call in body
                .syntax()
                .descendants()
                .filter_map(ast::MethodCallExpr::cast)
            {
                let receiver_is_param = matches!(
                    call.receiver(),
                    Some(ast::Expr::PathExpr(path)) if path.syntax().text() == binding.as_str()
                );
                let Some(method) = call.name_ref().map(|name| name.text().to_string()) else {
                    continue;
                };
                if !receiver_is_param {
                    continue;
                }
                if let Some(trait_name) = self.resolve_bound_method(bounds, &method) {
                    return Some(Entry {
                        name: function.name.clone(),
                        self_ty,
                        position,
                        trait_name,
                        method,
                    });
                }
            }
        }
        None
    }

    /// The one usable impl method of `<self_ty as trait_name>::method`.
    fn resolve_impl(&self, trait_name: &str, self_ty: &str, method: &str) -> Option<&ImplMethod> {
        let opaque = self.opaque_impls.iter().any(|(definition, call)| {
            (definition.contains(trait_name) || definition.contains(ANY_TRAIT))
                && call.contains(self_ty)
        });
        if opaque {
            return None;
        }
        let mut candidates = self.impls.iter().filter(|candidate| {
            candidate.trait_name == trait_name
                && candidate.self_ty == self_ty
                && candidate.method == method
        });
        match (candidates.next(), candidates.next()) {
            (Some(only), None) if only.usable => Some(only),
            _ => None,
        }
    }

    /// The indexed functions `test` runs through an entry's dispatch.
    fn reached_by(
        &self,
        test: &crate::analysis::facts::TestSummary,
        index: &RustIndex,
    ) -> BTreeSet<FunctionKey> {
        let mut reached = BTreeSet::new();
        let entries: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| test.calls.iter().any(|call| call.name == entry.name))
            .collect();
        if entries.is_empty() {
            return reached;
        }
        let Some(parse) = parse_clean_source_file(&test.body) else {
            return reached;
        };
        let root = parse.tree().syntax().clone();
        for entry in entries {
            if test.nested_fn_names.contains(&entry.name) {
                continue;
            }
            // The test's call is bound to the entry by its name alone. A
            // name the test file imports from a crate outside the workspace
            // is that crate's function, which the index cannot see (#16041
            // review). A glob import stays unread: a named limitation.
            // A local binding of the name (`let encode = |..| ..;`) in a
            // scope holding the call is not the workspace function either.
            if entry.self_ty.is_none()
                && (super::related_tests::file_imports_name_from_external_crate(
                    index,
                    &test.file,
                    &entry.name,
                ) || super::related_tests::body_pattern_shadows_a_call(
                    &test.body,
                    &entry.name,
                    None,
                ))
            {
                continue;
            }
            // The receiver gate below answers for the test as a whole, so
            // the argument must come from the one call it can be about: one
            // call of the name in the test's calls and one executed call in
            // its body. A second call may be on a receiver it never typed.
            if entry.self_ty.is_some()
                && test
                    .calls
                    .iter()
                    .filter(|call| call.name == entry.name)
                    .nth(1)
                    .is_some()
            {
                continue;
            }
            if let Some(self_ty) = &entry.self_ty
                && !index
                    .functions()
                    .iter()
                    .find(|function| function.name == entry.name)
                    .is_some_and(|function| {
                        super::related_tests::inherent_receiver_call_resolves(
                            test,
                            &entry.name,
                            self_ty,
                            Some(index),
                            Some(function),
                        )
                    })
            {
                continue;
            }
            let arguments = entry_call_arguments(&root, entry);
            if entry.self_ty.is_some() && arguments.len() != 1 {
                continue;
            }
            for argument in arguments {
                let Some(ty) = written_type(&argument) else {
                    continue;
                };
                let mut walk = Walk {
                    model: self,
                    index,
                    steps: 0,
                    visited: BTreeSet::new(),
                    reached: &mut reached,
                };
                walk.dispatch(&entry.trait_name, &ty, &entry.method);
            }
        }
        reached
    }
}

struct Walk<'m, 'r> {
    model: &'m Model,
    index: &'m RustIndex,
    steps: usize,
    visited: BTreeSet<String>,
    reached: &'r mut BTreeSet<FunctionKey>,
}

impl Walk<'_, '_> {
    fn enter(&mut self, identity: String) -> bool {
        if self.steps >= MAX_DISPATCH_STEPS || !self.visited.insert(identity) {
            return false;
        }
        self.steps += 1;
        true
    }

    fn dispatch(&mut self, trait_name: &str, self_ty: &str, method: &str) {
        let model = self.model;
        let Some(target) = model.resolve_impl(trait_name, self_ty, method) else {
            return;
        };
        if !self.enter(format!("<{self_ty} as {trait_name}>::{method}")) {
            return;
        }
        if let Some(key) = &target.indexed {
            self.reached.insert(key.clone());
        }
        self.body(&target.text, Some(self_ty), &target.file);
    }

    fn free(&mut self, function: &FunctionSummary) {
        if !self.enter(format!(
            "{}:{}",
            function.file.display(),
            function.start_line
        )) {
            return;
        }
        self.reached.insert(key_of(function));
        self.body(&function.body, None, &function.file);
    }

    fn body(&mut self, text: &str, self_ty: Option<&str>, file: &std::path::Path) {
        let Some(parse) = parse_clean_source_file(text) else {
            return;
        };
        let Some(item) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
            return;
        };
        let Some(body) = item.body() else {
            return;
        };
        let package = super::related_tests::package_prefix(file);
        for call in body.syntax().descendants().filter_map(ast::CallExpr::cast) {
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                continue;
            };
            let Some(path) = callee.path() else {
                continue;
            };
            let segments: Vec<String> = path
                .segments()
                .filter_map(|segment| segment.name_ref().map(|name| name.text().to_string()))
                .collect();
            match (segments.as_slice(), self_ty) {
                ([name], _) => {
                    if binds_name(body.syntax(), name) {
                        continue;
                    }
                    if !self.model.is_unique_name(name) {
                        continue;
                    }
                    let index = self.index;
                    let Some(function) = index
                        .functions()
                        .iter()
                        .find(|function| function.name == *name)
                    else {
                        continue;
                    };
                    if function.item.container == FunctionContainer::Free
                        && function.source_role == FunctionSourceRole::Production
                        && super::related_tests::package_prefix(&function.file) == package
                    {
                        self.free(function);
                    }
                }
                ([trait_name, method], Some(self_ty)) => {
                    let first_is_self = call
                        .arg_list()
                        .and_then(|list| list.args().next())
                        .is_some_and(|first| first.syntax().text() == "self");
                    let names_a_trait = self
                        .model
                        .sole_trait(trait_name)
                        .is_some_and(|decl| decl.methods.contains(method.as_str()))
                        && super::owner_pin::workspace_type_name_count(trait_name, self.index) == 0;
                    if first_is_self && names_a_trait {
                        let (trait_name, method) = (trait_name.clone(), method.clone());
                        self.dispatch(&trait_name, self_ty, &method);
                    }
                }
                _ => {}
            }
        }
    }
}

fn trait_decl(item: &ast::Trait) -> TraitDecl {
    let supertraits = match item.type_bound_list() {
        None => Some(Vec::new()),
        Some(list) => list
            .bounds()
            .filter(|bound| bound.lifetime().is_none())
            .map(|bound| match bound.ty() {
                Some(ast::Type::PathType(path)) if !path.syntax().text().contains_char('<') => {
                    Some(last_segment(&path.syntax().text().to_string()))
                }
                _ => None,
            })
            .collect(),
    };
    let methods = item
        .assoc_item_list()
        .map(|list| {
            list.assoc_items()
                .filter_map(|assoc| match assoc {
                    ast::AssocItem::Fn(function) => {
                        function.name().map(|name| name.text().to_string())
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    TraitDecl {
        supertraits,
        methods,
        generic: item.generic_param_list().is_some() || item.where_clause().is_some(),
    }
}

/// Each type parameter's plain-path trait bounds, inline and in the `where`
/// clause. `None` when a bound on a type parameter is not a plain path.
fn type_param_bounds(item: &ast::Fn) -> Option<BTreeMap<String, Vec<String>>> {
    let mut bounds: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for param in item.generic_param_list()?.type_or_const_params() {
        let ast::TypeOrConstParam::Type(param) = param else {
            continue;
        };
        let name = param.name()?.text().to_string();
        let entry = bounds.entry(name).or_default();
        if let Some(list) = param.type_bound_list() {
            entry.extend(plain_bounds(&list)?);
        }
    }
    if let Some(clause) = item.where_clause() {
        for predicate in clause.predicates() {
            let Some(ty) = predicate.ty().and_then(|ty| bare_type_param(&ty)) else {
                continue;
            };
            if let (Some(entry), Some(list)) = (bounds.get_mut(&ty), predicate.type_bound_list()) {
                entry.extend(plain_bounds(&list)?);
            }
        }
    }
    Some(bounds)
}

fn plain_bounds(list: &ast::TypeBoundList) -> Option<Vec<String>> {
    list.bounds()
        .filter(|bound| bound.lifetime().is_none())
        .map(|bound| match bound.ty() {
            Some(ast::Type::PathType(path)) if !path.syntax().text().contains_char('<') => {
                Some(last_segment(&path.syntax().text().to_string()))
            }
            _ => None,
        })
        .collect()
}

/// `I`, `&I` or `&mut I` as the bare name `I`.
fn bare_type_param(ty: &ast::Type) -> Option<String> {
    match ty {
        ast::Type::RefType(reference) => bare_type_param(&reference.ty()?),
        ast::Type::PathType(path) => {
            let path = path.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            let segment = path.segment()?;
            if segment.generic_arg_list().is_some() {
                return None;
            }
            Some(segment.name_ref()?.text().to_string())
        }
        _ => None,
    }
}

/// The argument texts at `entry`'s parameter position of every executed call
/// of it in the test: not in a nested item, a closure, an unpolled `async`
/// block or a branch a literal `if false`/`if true` never takes. A free entry's callee is the bare name;
/// a qualified path (`dep::encode(..)`) may name another crate's function,
/// which the index cannot count.
fn entry_call_arguments(root: &SyntaxNode, entry: &Entry) -> Vec<String> {
    let Some(function) = root.children().find_map(ast::Fn::cast) else {
        return Vec::new();
    };
    let function = function.syntax().clone();
    let pick = |list: Option<ast::ArgList>| {
        list.and_then(|list| list.args().nth(entry.position))
            .map(|argument| argument.syntax().text().to_string())
    };
    function
        .descendants()
        .filter(|node| {
            super::related_tests::node_executes_in(node, &function)
                && !inside_dead_branch(node, &function)
        })
        .filter_map(|node| {
            if entry.self_ty.is_some() {
                let call = ast::MethodCallExpr::cast(node)?;
                (call.name_ref()?.text() == entry.name.as_str()).then(|| pick(call.arg_list()))?
            } else {
                let call = ast::CallExpr::cast(node)?;
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                let path = callee.path()?;
                if path.qualifier().is_some() {
                    return None;
                }
                let segment = path.segment()?;
                (segment.name_ref()?.text() == entry.name.as_str())
                    .then(|| pick(call.arg_list()))?
            }
        })
        .collect()
}

/// Whether `node` sits in a branch a literal condition never takes: the
/// `then` body of `if false` or the `else` of `if true`.
fn inside_dead_branch(node: &SyntaxNode, function: &SyntaxNode) -> bool {
    let holds = |branch: Option<SyntaxNode>| {
        branch.is_some_and(|branch| branch.text_range().contains_range(node.text_range()))
    };
    node.ancestors()
        .take_while(|scope| scope != function)
        .filter_map(ast::IfExpr::cast)
        .any(|branch| {
            let Some(condition) = branch.condition() else {
                return false;
            };
            let literal = condition.syntax().text();
            (literal == "false" && holds(branch.then_branch().map(|then| then.syntax().clone())))
                || (literal == "true"
                    && holds(branch.else_branch().map(|other| match other {
                        ast::ElseBranch::Block(block) => block.syntax().clone(),
                        ast::ElseBranch::IfExpr(nested) => nested.syntax().clone(),
                    })))
        })
}

/// The type an argument's text writes down: a suffixed integer literal
/// (`0u128`) or a primitive's `MIN`/`MAX` (`u128::MAX`), in any parentheses.
fn written_type(argument: &str) -> Option<String> {
    let mut text = argument.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        text = inner.trim();
    }
    if let Some((ty, constant)) = text.split_once("::") {
        return (INTEGER_TYPES.contains(&ty) && matches!(constant, "MIN" | "MAX"))
            .then(|| ty.to_string());
    }
    if !text.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || text.starts_with("0x")
        || text.starts_with("0o")
        || text.starts_with("0b")
    {
        return None;
    }
    INTEGER_TYPES.iter().find_map(|suffix| {
        let digits = text.strip_suffix(suffix)?;
        (!digits.is_empty()
            && digits
                .bytes()
                .all(|byte| byte == b'_' || byte.is_ascii_digit()))
        .then(|| (*suffix).to_string())
    })
}

/// Expands one call of a `macro_rules!` whose first matching arm is a flat
/// run of literal tokens and `$x:ident` bindings and whose transcriber holds
/// no repetition. `None` for anything else, including an earlier arm this
/// reading cannot match or refute.
fn expand_flat_ident_macro(rules: &ast::MacroRules, arguments: &ast::TokenTree) -> Option<String> {
    let body = rules.token_tree()?;
    let call = tokens(arguments.syntax());
    let call = call.get(1..call.len().checked_sub(1)?)?;
    let arms: Vec<SyntaxNode> = body
        .syntax()
        .children()
        .filter(|child| ast::TokenTree::can_cast(child.kind()))
        .collect();
    for pair in arms.chunks(2) {
        let [matcher, transcriber] = pair else {
            return None;
        };
        let matcher = tokens(matcher);
        let matcher = matcher.get(1..matcher.len().checked_sub(1)?)?;
        let bindings = match flat_bindings(matcher, call)? {
            Some(bindings) => bindings,
            None => continue,
        };
        let text = transcriber.text().to_string();
        let inner = text.get(1..text.len().checked_sub(1)?)?;
        return substitute(inner, &bindings);
    }
    None
}

/// `Some(Some(bindings))` when `matcher` (flat literal tokens and
/// `$x:ident`) consumes `call` exactly, `Some(None)` when it provably does
/// not match, `None` when the matcher is not flat.
fn flat_bindings(matcher: &[String], call: &[String]) -> Option<Option<BTreeMap<String, String>>> {
    let mut bindings = BTreeMap::new();
    let (mut at, mut next) = (0, 0);
    let mut matched = true;
    while at < matcher.len() {
        if matcher.get(at).map(String::as_str) == Some("$") {
            let variable = matcher.get(at + 1)?;
            if matcher.get(at + 2).map(String::as_str) != Some(":")
                || matcher.get(at + 3).map(String::as_str) != Some("ident")
                || !is_ident(variable)
            {
                return None;
            }
            match call.get(next) {
                Some(token) if is_ident(token) => {
                    bindings.insert(variable.clone(), token.clone());
                }
                _ => matched = false,
            }
            at += 4;
        } else {
            if call.get(next) != matcher.get(at) {
                matched = false;
            }
            at += 1;
        }
        next += 1;
    }
    Some((matched && next == call.len()).then_some(bindings))
}

/// `text` with each `$name` replaced by its binding; `None` when a `$` is
/// left (a repetition, `$crate` or an unbound name).
fn substitute(text: &str, bindings: &BTreeMap<String, String>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(rest.get(..at)?);
        let after = rest.get(at + 1..)?;
        let end = after
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .unwrap_or(after.len());
        out.push_str(bindings.get(after.get(..end)?)?);
        rest = after.get(end..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// Non-trivia tokens, punctuation split into single characters.
fn tokens(node: &SyntaxNode) -> Vec<String> {
    let mut out = Vec::new();
    for token in node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
    {
        let text = token.text();
        if text.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '"' || ch == '\'')
        {
            out.push(text.to_string());
        } else {
            out.extend(text.chars().map(String::from));
        }
    }
    out
}

fn idents(node: &SyntaxNode) -> BTreeSet<String> {
    tokens(node)
        .into_iter()
        .filter(|token| is_ident(token))
        .collect()
}

fn is_ident(token: &str) -> bool {
    token.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
        && token.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// Whether a pattern inside `node` binds `name` (a `let`, closure parameter
/// or match arm), so a bare use of the name may mean that binding.
fn binds_name(node: &SyntaxNode, name: &str) -> bool {
    node.descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
        || node
            .descendants()
            .filter_map(ast::Fn::cast)
            .any(|nested| nested.name().is_some_and(|bound| bound.text() == name))
}

/// Whether `node` (a macro call or definition), a module holding it or its
/// file carries a `cfg` attribute, directly or as one a `cfg_attr` may inject
/// (`#[cfg_attr(all(), cfg(any()))]`). A `cfg_attr` that injects no `cfg`
/// (`no_std`, `derive`, `doc(cfg(..))`) does not gate the item.
fn item_is_cfg_gated(node: &SyntaxNode) -> bool {
    node.ancestors()
        .filter_map(ast::AnyHasAttrs::cast)
        .flat_map(|item| item.attrs().collect::<Vec<_>>())
        // Tokens without trivia: a comment between `cfg` and `(` changes
        // nothing.
        .map(|attr| {
            attr.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().to_string())
                .collect::<String>()
        })
        .any(|attr| {
            ["#[", "#!["].iter().any(|open| {
                attr.strip_prefix(open)
                    .and_then(|rest| rest.strip_suffix(']'))
                    .is_some_and(meta_gates)
            })
        })
}

/// Whether one attribute meta (trivia-free, without `#[`/`]`) gates its
/// item: `cfg(..)`, or a `cfg_attr(predicate, ..)` that injects one,
/// recursing into nested `cfg_attr`. `cfg_attr(docsrs, doc(cfg(..)))` only
/// annotates documentation, so it does not gate.
fn meta_gates(meta: &str) -> bool {
    if meta.starts_with("cfg(") {
        return true;
    }
    let Some(body) = meta
        .strip_prefix("cfg_attr(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    top_level_commas(body).into_iter().skip(1).any(meta_gates)
}

/// `text` split at commas outside any bracket or string literal.
fn top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start, mut in_string, mut escaped) = (0usize, 0, false, false);
    for (index, character) in text.char_indices() {
        if in_string {
            match (escaped, character) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn has_cfg<'a>(attrs: impl Iterator<Item = &'a String>) -> bool {
    attrs
        .map(|attr| attr.split_whitespace().collect::<String>())
        .any(|attr| attr.starts_with("#[cfg(") || attr.starts_with("#![cfg("))
}

fn last_segment(path: &str) -> String {
    path.rsplit("::").next().unwrap_or(path).trim().to_string()
}
