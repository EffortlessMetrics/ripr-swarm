//! #21514: places a test's `use` can reach something other than the
//! library that the scope table does not show.
//!
//! Each #21514 reading only withholds, and only on what this workspace's
//! source spells: the library's name bound to a module of this workspace
//! that holds another item of the owner's name, the name bound to another
//! crate by `extern crate`, `self` or a raw alias, and a first line the
//! compiler reads as an inner `cfg` while the parser reads a shebang.
//! A verified absolute import can bypass a local head binding (#22022).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName, HasVisibility};

use super::{
    FreeOwnerBinding, OwnerPinSyntax, RustIndex, ScopeContext, UsePath, composed_root,
    flattened_use_paths, mask_comments_and_strings, module_declaration_name,
    pop_super_across_files, starts_with_word, strip_raw, whole_word_offsets,
};

/// How many steps one reading takes through imports before it gives up.
const MAX_STEPS: usize = 96;

/// What the library's name is at the head of a `use`.
#[derive(Clone, Debug)]
pub(super) enum Rebound {
    /// Nothing the source spells takes the name: the library.
    No,
    /// A module of this workspace.
    Module(PathBuf, Vec<String>),
    /// Another crate's item under the name.
    Foreign,
}

/// The files `mod` declarations mount, per (parent file, module name),
/// each with the declaration's line.
pub(super) type Mounts = BTreeMap<(PathBuf, String), Vec<(PathBuf, usize)>>;

fn mounts<'s>(index: &RustIndex, syntax: &'s OwnerPinSyntax) -> &'s Mounts {
    syntax.mounts.get_or_init(|| {
        let mut mounts = Mounts::new();
        for (child, _) in index.files().iter() {
            let Some(context) = index.execution_context(child) else {
                continue;
            };
            for edge in &context.edges {
                if &edge.child != child || edge.block_level {
                    continue;
                }
                if let Some(name) = module_declaration_name(&edge.declaration) {
                    let slot = mounts.entry((edge.parent.clone(), name)).or_default();
                    if !slot.contains(&(child.clone(), edge.line)) {
                        slot.push((child.clone(), edge.line));
                    }
                }
            }
        }
        mounts
    })
}

/// What a scope makes of a library name, per file of the owner. The
/// third part is the name alone for the module scope, and `body`, the
/// name and the imports for the block of a test body, which is another
/// question also when it holds no import.
pub(super) type ReboundMemo = BTreeMap<(PathBuf, Vec<String>, Vec<String>, PathBuf), Rebound>;

/// Whether the module a path ends in hands out a look-alike: the module
/// the path starts from and who reads it, then the library's name, the
/// owner's and the rest of the path, and the owner's file.
pub(super) type TwinMemo = BTreeMap<(OwnedPlace, OwnedPlace, Vec<String>, PathBuf), bool>;

/// The (parent, child) pairs of the `mod` declarations above a file.
pub(super) type Ancestry = std::sync::Arc<Vec<(PathBuf, PathBuf)>>;

/// The module a path is read from.
type Place<'p> = (&'p Path, &'p [String]);

/// A [`Place`] that outlives the reading that found it.
type OwnedPlace = (PathBuf, Vec<String>);

/// One question of a walk: a name in a module, as a viewer sees it.
type Question = (OwnedPlace, String, Option<OwnedPlace>);

fn question(target: Place<'_>, name: &str, viewer: Option<Place<'_>>) -> Question {
    let owned = |place: Place<'_>| (place.0.to_path_buf(), place.1.to_vec());
    (owned(target), name.to_string(), viewer.map(owned))
}

/// [`first_line_hides_attribute`] for `file` and every file that mounts
/// it: a `cfg` on a parent's first line drops the subtree.
pub(super) fn first_line_hides_file(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    file: &Path,
    source: &str,
) -> bool {
    if first_line_hides_attribute(source) {
        return true;
    }
    if let Some(known) = syntax.first_line_memo.borrow().get(file) {
        return *known;
    }
    let hidden = ancestry(index, syntax, file).iter().any(|(parent, _)| {
        index
            .files()
            .get(parent)
            .is_some_and(|facts| first_line_hides_attribute(&facts.data().source))
    });
    syntax
        .first_line_memo
        .borrow_mut()
        .insert(file.to_path_buf(), hidden);
    hidden
}

/// The (parent, child) pairs of every `mod` declaration above `file`.
pub(super) fn ancestry(index: &RustIndex, syntax: &OwnerPinSyntax, file: &Path) -> Ancestry {
    if let Some(known) = syntax.ancestry.borrow().get(file) {
        return std::sync::Arc::clone(known);
    }
    let pairs = std::sync::Arc::new(index.execution_context(file).map_or_else(
        Vec::new,
        |context| {
            context
                .edges
                .iter()
                .map(|edge| (edge.parent.clone(), edge.child.clone()))
                .collect()
        },
    ));
    syntax
        .ancestry
        .borrow_mut()
        .insert(file.to_path_buf(), std::sync::Arc::clone(&pairs));
    pairs
}

/// Whether the compiler reads `source`'s first line as an inner `cfg` or
/// `cfg_attr` attribute while the parser reads it as a shebang: `#!`
/// followed, across plain comments and whitespace, by `[cfg`. Such an
/// attribute may drop the whole file. A doc comment is a token, so the
/// line before it stays a shebang.
pub(super) fn first_line_hides_attribute(source: &str) -> bool {
    let Some(mut rest) = source.strip_prefix("#!") else {
        return false;
    };
    if rest
        .trim_start_matches([' ', '\t', '\n', '\r'])
        .starts_with('[')
    {
        // The parser reads the attribute itself.
        return false;
    }
    loop {
        rest = rest.trim_start_matches(pattern_white_space);
        if let Some(after) = rest.strip_prefix("//") {
            if after.starts_with('!') || (after.starts_with('/') && !after.starts_with("//")) {
                return false;
            }
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("/*") {
            let doc = after.starts_with('!')
                || (after.starts_with('*') && !after.starts_with("**") && !after.starts_with("*/"));
            if doc {
                return false;
            }
            let mut depth = 1usize;
            let mut at = 0usize;
            let bytes = after.as_bytes();
            while depth > 0 {
                match (bytes.get(at), bytes.get(at + 1)) {
                    (Some(b'/'), Some(b'*')) => {
                        depth += 1;
                        at += 2;
                    }
                    (Some(b'*'), Some(b'/')) => {
                        depth -= 1;
                        at += 2;
                    }
                    (Some(_), _) => at += 1,
                    (None, _) => return false,
                }
            }
            let Some(tail) = after.get(at..) else {
                return false;
            };
            rest = tail;
        } else {
            let Some(attribute) = rest.strip_prefix('[') else {
                return false;
            };
            // Comments may sit between the bracket and the name.
            let masked =
                mask_comments_and_strings(&attribute[..attribute.floor_char_boundary(256)]);
            let attribute = masked.trim_start();
            let attribute = attribute.strip_prefix("r#").unwrap_or(attribute);
            if starts_with_word(attribute, "cfg") || starts_with_word(attribute, "cfg_attr") {
                return true;
            }
            // Further inner attributes on the line the parser skipped.
            // An item's body on that line holds its own inner attributes.
            let line = source.split_once('\n').map_or(source, |(line, _)| line);
            let line = mask_comments_and_strings(line);
            let line = line.split_once('{').map_or(line.as_str(), |(head, _)| head);
            return line.match_indices('[').any(|(at, _)| {
                let name = line[at + 1..].trim_start();
                let name = name.strip_prefix("r#").unwrap_or(name);
                line[..at]
                    .trim_end()
                    .strip_suffix('!')
                    .is_some_and(|before| before.trim_end().ends_with('#'))
                    && (starts_with_word(name, "cfg") || starts_with_word(name, "cfg_attr"))
            });
        }
    }
}

/// The parser's whitespace set (`Pattern_White_Space`).
fn pattern_white_space(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '\u{b}'
            | '\u{c}'
            | '\u{85}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// #22022: both the binding and the input reading have to agree on
/// which mentions are calls. The import itself never runs the function.
pub(in crate::analysis) struct AbsoluteLibraryBinding {
    head: String,
    in_body: bool,
    pub(in crate::analysis) non_calls: usize,
}

impl OwnerPinSyntax {
    /// The direct, unconditional absolute import of `name` in an integration test.
    pub(in crate::analysis) fn absolute_library_binding(
        index: &RustIndex,
        test: &super::TestSummary,
        owner_file: &Path,
        name: &str,
    ) -> Option<AbsoluteLibraryBinding> {
        use crate::analysis::classify::call_identity::{package_key_in, under_tests_dir};

        if !under_tests_dir(&test.file) {
            return None;
        }
        let source = index.source_syntax.get(index, &test.file)?;
        let scopes = source.name_scopes(test)?;
        let [body, module, ..] = scopes.scopes.as_slice() else {
            return None;
        };
        // A compact body import can shadow the module import. An import
        // inside a nested block cannot settle the binding for the test.
        let in_body = body.imports_of(name).next().is_some();
        if !body.fn_body
            || module.fn_body
            || body.block_binds(name)
            || body.defines.contains(name)
            || body.macro_may_bind(name)
            || body.local_bindings.contains_key(name)
            || (!in_body && !body.globs.is_empty())
        {
            return None;
        }
        let scope = if in_body { body } else { module };
        let mut imports = scope.imports.iter().filter(|item| item.bound == name);
        let (Some(actual), None) = (imports.next(), imports.next()) else {
            return None;
        };
        let [head, leaf] = actual.absolute_path.as_deref()? else {
            return None;
        };
        if actual.conditional
            || leaf != name
            || package_key_in(index, &test.file) != package_key_in(index, owner_file)
            || !index
                .member_crates
                .foreign_dependency_names(&test.file)
                .extern_prelude_paths
            || !index
                .member_crates
                .test_import_names(&test.file, owner_file, false)
                .contains(head)
        {
            return None;
        }
        // A local module or `use` cannot redirect an extern-prelude path.
        // A root `extern crate` alias can, even for a nested test. An item
        // macro or a first line skipped by the parser can hide such an alias.
        let roots = &index.execution_context(&test.file)?.roots;
        let tree = source.tree()?;
        if roots.len() != 1
            || !roots.contains(&test.file)
            || tree.shebang_token().is_some()
            || tree.items().any(|item| match item {
                ast::Item::ExternCrate(item) => item
                    .rename()
                    .and_then(|rename| rename.name())
                    .is_some_and(|name| strip_raw(name.text()) == head),
                ast::Item::MacroCall(_) => true,
                _ => false,
            })
        {
            return None;
        }
        let non_calls = absolute_non_calls(test, head, name, in_body)?;
        Some(AbsoluteLibraryBinding {
            head: head.clone(),
            in_body,
            non_calls,
        })
    }
}

/// Only direct comparisons with all mentions accounted for. Otherwise,
/// e.g. `let spare = price(2);` beside an assertion on `price(0)`, the
/// input reading may see an extra call and credit an unchanged result.
fn absolute_non_calls(
    test: &super::TestSummary,
    head: &str,
    name: &str,
    in_body: bool,
) -> Option<usize> {
    if test.assertions.is_empty()
        || !test.assertions.iter().all(|oracle| {
            super::is_plain_macro(&oracle.text, "assert_eq")
                && super::assertion_comparison_operands(&oracle.text).is_some_and(|operands| {
                    super::compared_mentions(&operands, name) == 1
                        && operands
                            .iter()
                            .any(|side| super::direct_call_name(side) == Some(name))
                })
        })
    {
        return None;
    }
    let mentions = whole_word_offsets(&mask_comments_and_strings(&test.body), name).len();
    let extra = mentions.checked_sub(test.assertions.len())?;
    let mut non_calls = usize::from(in_body);
    if extra > non_calls {
        // The issue's `let _ = app::price;` names the local item without
        // calling it. Never discount a call, binding or assertion here.
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&test.body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        for statement in function.body()?.stmt_list()?.statements() {
            if let ast::Stmt::LetStmt(binding) = statement
                && matches!(binding.pat()?, ast::Pat::WildcardPat(_))
                && binding.let_else().is_none()
                && let Some(ast::Expr::PathExpr(value)) = binding.initializer()
                && let Some(path) = value.path()
                && path
                    .qualifier()
                    .and_then(|part| part.as_single_name_ref())
                    .is_some_and(|part| part.text() == head)
                && path.segment()?.name_ref()?.text() == name
            {
                non_calls += 1;
            }
        }
    }
    (extra == non_calls).then_some(non_calls)
}

impl FreeOwnerBinding<'_> {
    pub(super) fn absolute_library_import(
        &self,
        import: &UsePath,
        test: &super::TestSummary,
        in_body: bool,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some((first, middle)) = super::split_binding_use(import, self.name) else {
            return false;
        };
        middle.is_empty()
            && OwnerPinSyntax::absolute_library_binding(index, test, self.owner_file, self.name)
                .is_some_and(|binding| binding.head == first && binding.in_body == in_body)
            && syntax.target_roots(index).root(&test.file, index).as_ref() == Some(&test.file)
            && !syntax.file_cfg_gated(index, &test.file)
            && !syntax.file_cfg_gated(index, self.owner_file)
            && self.direct_public_function(index)
            && self.resolved_module_delivers_owner(
                self.owner_file.clone(),
                Vec::new(),
                &[],
                index,
                syntax,
            )
    }

    /// Only a direct public function in this library root. Keep the
    /// ordinary reading for re-exports and conditional declarations.
    fn direct_public_function(&self, index: &RustIndex) -> bool {
        let Some(source) = index.source_syntax.get(index, self.owner_file) else {
            return false;
        };
        let Some(tree) = source.tree() else {
            return false;
        };
        tree.items().any(|item| {
            let ast::Item::Fn(function) = item else {
                return false;
            };
            function.fn_token().is_some_and(|token| {
                source.line(token.text_range().start()) == self.owner_start_line
            }) && function
                .name()
                .is_some_and(|name| strip_raw(name.text()) == self.name)
                && function
                    .visibility()
                    .is_some_and(|visibility| visibility.syntax().text() == "pub")
                && !super::has_cfg_attr(&function)
        })
    }
}

/// Whether `first`, the owner library's name at the head of a `use` in
/// `scope`, is spelled there as something that is not the library and
/// can hand out another `owner`: `extern crate other as first`, which in
/// the crate root puts the name in every module's extern prelude; an
/// import of another crate's item through `self` or under a raw alias;
/// or a module of this workspace, declared in the scope or imported,
/// where the module that `middle`, the rest of the path, names there
/// holds a constant, static or struct named `owner` or re-exports one.
pub(super) fn crate_name_rebound(
    (first, middle): (&str, &[&str]),
    owner: &str,
    scope: ScopeContext<'_>,
    owner_file: &Path,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let first = strip_raw(first);
    let key = (
        scope.file.to_path_buf(),
        scope.stack.to_vec(),
        vec![first.to_string()],
        owner_file.to_path_buf(),
    );
    let known = syntax.rebound_memo.borrow().get(&key).cloned();
    let rebound = known.unwrap_or_else(|| {
        let rebound = scope_rebinding(first, scope, owner_file, index, syntax);
        syntax
            .rebound_memo
            .borrow_mut()
            .insert(key, rebound.clone());
        rebound
    });
    match rebound {
        Rebound::No => false,
        Rebound::Foreign => true,
        Rebound::Module(file, stack) => Walk::new(first, owner, owner_file, index, syntax)
            .leads_to_twin((&file, &stack), middle, (scope.file, scope.stack)),
    }
}

/// What `first` is bound to in `scope`, whatever the owner.
fn scope_rebinding(
    first: &str,
    scope: ScopeContext<'_>,
    owner_file: &Path,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Rebound {
    let root = composed_root(scope.file, index);
    if extern_crate_renames_to(index, scope.file, first)
        || (root != scope.file && extern_crate_renames_to(index, &root, first))
    {
        return Rebound::Foreign;
    }
    let walk = Walk::new(first, "", owner_file, index, syntax);
    // `extern crate fx;` in the module is the library, whatever else
    // a glob or a parent gives the name to.
    if walk
        .items(scope.file, scope.stack)
        .iter()
        .any(|item| match item {
            ast::Item::ExternCrate(item) => {
                item.rename().is_none()
                    && item
                        .name_ref()
                        .is_some_and(|krate| strip_raw(krate.text()) == first)
            }
            _ => false,
        })
    {
        return Rebound::No;
    }
    if walk.declares_module(scope.file, scope.stack, first) {
        return match walk.child_module(scope.file, scope.stack, first) {
            Some((file, stack)) => Rebound::Module(file, stack),
            None => Rebound::No,
        };
    }
    let uses = walk.live_uses((scope.file, scope.stack), None);
    match walk.uses_rebind(&uses, scope.file, scope.stack) {
        // A glob may bring a module of the name (`use super::*;`).
        // An import of the name under a `cfg` takes it from the glob in
        // the builds that keep it; which build this is stays unread.
        Rebound::No if walk.gated_use_binds(scope.file, scope.stack, first) => Rebound::No,
        Rebound::No if uses.iter().any(|use_path| use_path.path.ends_with("::*")) => walk
            .module_named(scope.file, scope.stack, first, None)
            .map_or(Rebound::No, |(file, stack)| Rebound::Module(file, stack)),
        rebound => rebound,
    }
}

/// The direct items of every module spelled `stack` in `file`, without
/// modules some build drops.
pub(super) fn module_items(index: &RustIndex, file: &Path, stack: &[String]) -> Vec<ast::Item> {
    let Some(tree) = index
        .source_syntax
        .get(index, file)
        .and_then(|syntax| syntax.tree())
    else {
        return Vec::new();
    };
    let mut level: Vec<ast::Item> = tree.items().collect();
    for segment in stack {
        level = level
            .into_iter()
            .filter_map(|item| match item {
                // A module some build drops is not entered.
                ast::Item::Module(module)
                    if module
                        .name()
                        .is_some_and(|name| strip_raw(name.text()) == segment.as_str())
                        && !gated(&module, true) =>
                {
                    module.item_list()
                }
                _ => None,
            })
            .flat_map(|list| list.items())
            .collect();
    }
    level
}

/// The offset of the top-level `#[macro_use] mod`, under no `cfg`, by
/// which `scope_file` itself mounts `definition_file`: after it, a
/// `macro_rules!` at the top of that file is in textual scope.
///
/// A definition that a file above brings into scope is not looked for:
/// another target may compile `scope_file` without it, also through a
/// mount this index does not show.
pub(super) fn macro_use_mount_offset(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    definition_file: &Path,
    scope_file: &Path,
) -> Option<u32> {
    let names: Vec<&str> = mounts(index, syntax)
        .range((scope_file.to_path_buf(), String::new())..)
        .take_while(|((parent, _), _)| parent == scope_file)
        .filter(|(_, children)| children.iter().any(|(child, _)| child == definition_file))
        .map(|((_, name), _)| name.as_str())
        .collect();
    if names.is_empty() {
        return None;
    }
    let tree = index.source_syntax.get(index, scope_file)?.tree()?;
    tree.items().find_map(|item| match item {
        ast::Item::Module(module)
            if module.item_list().is_none()
                && !gated(&module, true)
                && module
                    .name()
                    .is_some_and(|name| names.contains(&strip_raw(name.text())))
                && module.attrs().any(|attr| {
                    attr.syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect::<String>()
                        == "#[macro_use]"
                }) =>
        {
            Some(module.syntax().text_range().start().into())
        }
        _ => None,
    })
}

/// What a test body's own block makes of the head of its `use`.
pub(super) enum BodyHead {
    /// Nothing in the block binds it: the module scope decides.
    Free,
    /// The block binds it to the library or to a module that hands out
    /// no other `owner`; the module scope's binding is shadowed.
    Bound,
    /// The block binds it to something that hands out another `owner`.
    Twin,
}

/// [`crate_name_rebound`] for imports written in a test body: the
/// statements of the body's own block, without those under an attribute
/// that names `cfg`. An import in a nested block does not reach the
/// body's `use`.
pub(super) fn body_head(
    body: &str,
    (first, middle): (&str, &[&str]),
    owner: &str,
    scope: ScopeContext<'_>,
    owner_file: &Path,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> BodyHead {
    let first = strip_raw(first);
    if whole_word_offsets(body, first).len() < 2 {
        return BodyHead::Free;
    }
    let (uses, extern_crate, binds) = body_block_uses(body, first);
    let here = (scope.file, scope.stack);
    let mut read = vec!["body".to_string(), first.to_string()];
    for use_path in &uses {
        read.push(use_path.path.clone());
        read.push(use_path.alias.clone().unwrap_or_default());
    }
    let key = (
        scope.file.to_path_buf(),
        scope.stack.to_vec(),
        read,
        owner_file.to_path_buf(),
    );
    let known = syntax.rebound_memo.borrow().get(&key).cloned();
    let rebound = known.unwrap_or_else(|| {
        let rebound = Walk::new(first, owner, owner_file, index, syntax).uses_rebind(
            &uses,
            scope.file,
            scope.stack,
        );
        syntax
            .rebound_memo
            .borrow_mut()
            .insert(key, rebound.clone());
        rebound
    });
    match rebound {
        Rebound::No if extern_crate == Some(true) => BodyHead::Twin,
        // Whatever else binds the name there, this reading does not
        // follow it; it shadows the module scope all the same.
        Rebound::No if binds => BodyHead::Bound,
        Rebound::No => BodyHead::Free,
        Rebound::Foreign => BodyHead::Twin,
        Rebound::Module(file, stack) => {
            if Walk::new(first, owner, owner_file, index, syntax).leads_to_twin(
                (&file, &stack),
                middle,
                here,
            ) {
                BodyHead::Twin
            } else {
                BodyHead::Bound
            }
        }
    }
}

/// `statement` after its attributes and visibility.
fn without_attributes(statement: &str) -> &str {
    let mut rest = statement.trim_start();
    while let Some(after) = rest.strip_prefix('#') {
        let Some(close) = after.find(']') else {
            return rest;
        };
        rest = after[close + 1..].trim_start();
    }
    if let Some(after) = rest.strip_prefix("pub") {
        let after = after.trim_start();
        rest = match after
            .strip_prefix('(')
            .and_then(|inner| inner.split_once(')'))
        {
            Some((_, tail)) => tail.trim_start(),
            None => after,
        };
    }
    rest
}

/// `statement` from its `use` keyword on, when it is a `use` under no
/// attribute that names `cfg`; other attributes and a visibility are
/// passed over.
fn plain_use(statement: &str) -> Option<&str> {
    let mut rest = statement.trim_start();
    while let Some(after) = rest.strip_prefix('#') {
        let close = after.find(']')?;
        let attribute: String = after[..close].split_whitespace().collect();
        if attribute.contains("cfg") && !matches!(attribute.as_str(), "[cfg(all())" | "[cfg(test)")
        {
            return None;
        }
        rest = after[close + 1..].trim_start();
    }
    if let Some(after) = rest.strip_prefix("pub") {
        let after = after.trim_start();
        rest = match after.strip_prefix('(') {
            Some(inner) => inner.split_once(')')?.1.trim_start(),
            None => after,
        };
    }
    starts_with_word(rest, "use").then_some(rest)
}

/// The `use` statements written directly in a function body's block,
/// and whether an `extern crate` written there binds `first`: to
/// another crate (`Some(true)`) or to the library (`Some(false)`).
fn body_block_uses(body: &str, first: &str) -> (Vec<UsePath>, Option<bool>, bool) {
    let masked = mask_comments_and_strings(body);
    let mut uses = Vec::new();
    let mut extern_crate = None;
    let mut binds = false;
    let mut depth = 0usize;
    let mut start = None;
    for (at, character) in masked.char_indices() {
        match character {
            '{' => {
                depth += 1;
                if depth == 1 {
                    start = Some(at + 1);
                }
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    // A nested block or a `use` tree closes; a statement
                    // that is no `use` ends with its block.
                    let statement = start.and_then(|from| masked.get(from..at));
                    if statement
                        .is_some_and(|text| !starts_with_word(without_attributes(text), "use"))
                    {
                        start = Some(at + 1);
                    }
                }
            }
            ';' if depth == 1 => {
                if let Some(statement) = start.and_then(|from| masked.get(from..=at)) {
                    if let Some(statement) = plain_use(statement) {
                        uses.extend(flattened_use_paths(statement));
                    }
                    // Any `use` or `extern crate` of the name, under
                    // whatever attribute or visibility.
                    let bare = without_attributes(statement);
                    if starts_with_word(bare, "use") {
                        binds |= flattened_use_paths(bare).iter().any(|use_path| {
                            let (segments, _) = path_segments(use_path);
                            match use_path.alias.as_deref() {
                                Some(alias) => strip_raw(alias) == first,
                                // `use fx::{self};` names what the
                                // enclosing scope calls `fx`.
                                None => {
                                    segments.last() == Some(&first)
                                        && (segments.len() > 1 || use_path.path.starts_with("::"))
                                }
                            }
                        });
                    }
                    let mut words = bare.trim_end_matches(';').split_whitespace();
                    if words.next() == Some("extern") && words.next() == Some("crate") {
                        let krate = words.next().map(strip_raw);
                        match (words.next(), words.next().map(strip_raw), words.next()) {
                            (None, _, _) if krate == Some(first) => binds = true,
                            (Some("as"), Some(alias), None) if alias == first => {
                                binds = true;
                                if statement.trim_start().starts_with("extern") {
                                    extern_crate =
                                        Some(krate != Some(first) && krate != Some("self"));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                start = Some(at + 1);
            }
            _ => {}
        }
    }
    (uses, extern_crate, binds)
}

struct Walk<'a> {
    first: &'a str,
    /// The changed function's name.
    owner: &'a str,
    owner_file: &'a Path,
    index: &'a RustIndex,
    syntax: &'a OwnerPinSyntax,
    steps: Cell<usize>,
    /// [`Walk::module_named`] answers; `None` too while one is being
    /// worked out, so that a glob whose own path starts at the name
    /// looked for (`use std::fmt::*;` asked for `std`) does not ask again.
    modules: RefCell<BTreeMap<Question, Option<OwnedPlace>>>,
    /// The modules [`Walk::holds_twin`] entered. A found look-alike ends
    /// the walk, so one entered before holds none.
    entered: RefCell<BTreeSet<Question>>,
}

/// Whether an attribute of `node` names `cfg` or `cfg_attr`, under any
/// spelling, so that some build may drop the item. `cfg(all())` never
/// does, and `cfg(test)` does not for a viewer in the same crate
/// (`test_on`), whose tests are what is being read.
pub(super) fn gated(node: &impl HasAttrs, test_on: bool) -> bool {
    node.attrs().any(|attr| {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let name = text
            .trim_start_matches('#')
            .trim_start_matches('!')
            .trim_start_matches('[');
        if name == "cfg(all())]" || (test_on && name == "cfg(test)]") {
            return false;
        }
        let name = name.strip_prefix("r#").unwrap_or(name);
        starts_with_word(name, "cfg") || starts_with_word(name, "cfg_attr")
    })
}

/// A `use` path's segments without a leading `::` or a trailing `self`,
/// and whether it ended in `self`.
fn path_segments(use_path: &UsePath) -> (Vec<&str>, bool) {
    let path = use_path.path.strip_prefix("::").unwrap_or(&use_path.path);
    let mut segments: Vec<&str> = path.split("::").map(strip_raw).collect();
    let through_self = segments.len() > 1 && segments.last() == Some(&"self");
    if through_self {
        segments.pop();
    }
    (segments, through_self)
}

impl<'a> Walk<'a> {
    fn new(
        first: &'a str,
        owner: &'a str,
        owner_file: &'a Path,
        index: &'a RustIndex,
        syntax: &'a OwnerPinSyntax,
    ) -> Self {
        Walk {
            first,
            owner,
            owner_file,
            index,
            syntax,
            steps: Cell::new(0),
            modules: RefCell::default(),
            entered: RefCell::default(),
        }
    }

    /// `importer` when module `target` is neither it nor one of its
    /// ancestors, so that only items whose visibility reaches the
    /// importer are seen there.
    fn seen_from<'p>(&self, target: Place<'_>, importer: Place<'p>) -> Option<Place<'p>> {
        if target.0 == importer.0 {
            return (!importer.1.starts_with(target.1)).then_some(importer);
        }
        // A file that mounts the importer's file is an ancestor at its
        // root; deeper inline scopes of it are not told apart.
        let ancestor = ancestry(self.index, self.syntax, importer.0)
            .iter()
            .any(|(parent, _)| parent == target.0);
        (!ancestor).then_some(importer)
    }

    /// Whether an item of module `target` with `visibility` is seen by
    /// `viewer` (`None`: from the module itself or a descendant).
    fn visible(
        &self,
        visibility: Option<ast::Visibility>,
        target: Place<'_>,
        viewer: Option<Place<'_>>,
    ) -> bool {
        let Some(viewer) = viewer else {
            return true;
        };
        let Some(visibility) = visibility else {
            return false;
        };
        let text: String = visibility
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let same_crate = || self.share_a_root(target.0, viewer.0);
        // The module a restriction names, read from the item's module.
        let within = |path: &[&str]| {
            self.module_at(path, target.0, target.1)
                .is_some_and(|(file, stack)| {
                    if viewer.0 == file {
                        viewer.1.starts_with(&stack)
                    } else {
                        stack.is_empty() && self.mounted_under(viewer.0, &file, 8)
                    }
                })
        };
        match text.as_str() {
            "pub" => true,
            "pub(crate)" | "pub(incrate)" => same_crate(),
            "pub(self)" | "pub(inself)" => false,
            "pub(super)" | "pub(insuper)" => within(&["super"]),
            _ => text
                .strip_prefix("pub(in")
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|path| {
                    let segments: Vec<&str> = path.split("::").map(strip_raw).collect();
                    within(&segments)
                }),
        }
    }

    /// Whether `file` or a file above it is mounted by more than one
    /// parent.
    fn mounted_more_than_once(&self, file: &Path, depth: usize) -> bool {
        let pairs = ancestry(self.index, self.syntax, file);
        let mut parents: Vec<&Path> = pairs
            .iter()
            .filter(|(_, child)| child == file)
            .map(|(parent, _)| parent.as_path())
            .collect();
        parents.sort();
        parents.dedup();
        match parents.as_slice() {
            [] => false,
            [parent] => depth > 0 && self.mounted_more_than_once(parent, depth - 1),
            _ => true,
        }
    }

    /// Whether `file` is mounted, through at most `depth` `mod`
    /// declarations, below `ancestor`.
    fn mounted_under(&self, file: &Path, ancestor: &Path, depth: usize) -> bool {
        depth > 0
            && ancestry(self.index, self.syntax, file)
                .iter()
                .any(|(parent, child)| {
                    child == file
                        && (parent == ancestor || self.mounted_under(parent, ancestor, depth - 1))
                })
    }

    /// Whether `viewer` reads `target` from the same crate, where
    /// `cfg(test)` is on for the tests being read.
    fn test_on(&self, target: Place<'_>, viewer: Option<Place<'_>>) -> bool {
        viewer.is_none_or(|viewer| self.share_a_root(target.0, viewer.0))
    }

    /// The crate roots `file` is compiled under: the files above it that
    /// nothing mounts, or the file itself.
    fn roots(&self, file: &Path) -> Vec<PathBuf> {
        let pairs = ancestry(self.index, self.syntax, file);
        let children: std::collections::BTreeSet<&PathBuf> =
            pairs.iter().map(|(_, child)| child).collect();
        let roots: Vec<PathBuf> = pairs
            .iter()
            .map(|(parent, _)| parent)
            .filter(|parent| !children.contains(parent))
            .cloned()
            .collect();
        if roots.is_empty() {
            vec![file.to_path_buf()]
        } else {
            roots
        }
    }

    /// Whether some target compiles both files.
    fn share_a_root(&self, one: &Path, other: &Path) -> bool {
        let roots = self.roots(one);
        self.roots(other).iter().any(|root| roots.contains(root))
    }

    fn step(&self) -> bool {
        self.steps.set(self.steps.get() + 1);
        self.steps.get() <= MAX_STEPS
    }

    /// The file and stack of `mod name` declared in module `stack` of
    /// `file`, also when the child's file is mounted more than once.
    fn child_module(
        &self,
        file: &Path,
        stack: &[String],
        name: &str,
    ) -> Option<(PathBuf, Vec<String>)> {
        if let Some(child) =
            FreeOwnerBinding::local_module_child(file, stack, name, self.index, self.syntax)
        {
            return Some(child);
        }
        // Mounted more than once, or declared in an inline module.
        let scopes = self.syntax.file_scopes(self.index, file)?;
        let source = &self.index.files().get(file)?.data().source;
        let key = (file.to_path_buf(), name.to_string());
        let mut children = mounts(self.index, self.syntax)
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|(_, line)| {
                scopes
                    .scope_at(source, *line)
                    .is_some_and(|scope| scope.stack == stack)
            })
            .map(|(child, _)| child.clone());
        match (children.next(), children.next()) {
            (Some(child), None) => Some((child, Vec::new())),
            _ => None,
        }
    }

    /// [`Walk::holds_twin`] for the owner's name in the module that
    /// `middle` names from `target`: `use fx::math::scale;` reads
    /// `fx::math`. A path this reading cannot follow holds none.
    /// The answer is kept for the run: every test of a scope asks it.
    fn leads_to_twin(&self, target: Place<'_>, middle: &[&str], viewer: Place<'_>) -> bool {
        let owned = |place: Place<'_>| (place.0.to_path_buf(), place.1.to_vec());
        let mut names = vec![self.first.to_string(), self.owner.to_string()];
        names.extend(middle.iter().map(|segment| segment.to_string()));
        let key = (
            owned(target),
            owned(viewer),
            names,
            self.owner_file.to_path_buf(),
        );
        if let Some(known) = self.syntax.twin_memo.borrow().get(&key) {
            return *known;
        }
        let twin = self.leads_to_twin_uncached(target, middle, viewer);
        self.syntax.twin_memo.borrow_mut().insert(key, twin);
        twin
    }

    fn leads_to_twin_uncached(
        &self,
        target: Place<'_>,
        middle: &[&str],
        viewer: Place<'_>,
    ) -> bool {
        let mut at = (target.0.to_path_buf(), target.1.to_vec());
        for segment in middle {
            let seen = self.seen_from((&at.0, &at.1), viewer);
            let Some(next) = self.module_named(&at.0, &at.1, strip_raw(segment), seen) else {
                return false;
            };
            at = next;
        }
        self.holds_twin((&at.0, &at.1), self.owner, viewer)
    }

    /// Whether module `target`, as `viewer` sees it, hands out an item
    /// named `name` that is not the owner function: a constant, static or
    /// struct of the name, or a re-export or glob that leads to one in
    /// this workspace. Under another name a function counts too.
    fn holds_twin(&self, target: Place<'_>, name: &str, viewer: Place<'_>) -> bool {
        let seen = self.seen_from(target, viewer);
        if !self
            .entered
            .borrow_mut()
            .insert(question(target, name, seen))
            || !self.step()
        {
            return false;
        }
        let named =
            |found: Option<ast::Name>| found.is_some_and(|found| strip_raw(found.text()) == name);
        let test_on = self.test_on(target, seen);
        let items = self.items(target.0, target.1);
        if items.iter().any(|item| match item {
            ast::Item::Static(item) => {
                named(item.name())
                    && !gated(item, test_on)
                    && self.visible(item.visibility(), target, seen)
            }
            ast::Item::Const(item) => {
                named(item.name())
                    && !gated(item, test_on)
                    && self.visible(item.visibility(), target, seen)
            }
            // A braced struct has no value of its name.
            ast::Item::Struct(item) => {
                named(item.name())
                    && !matches!(item.field_list(), Some(ast::FieldList::RecordFieldList(_)))
                    && !gated(item, test_on)
                    && self.visible(item.visibility(), target, seen)
            }
            // Under the owner's name a function is the owner itself:
            // any other was refused before this reading.
            ast::Item::Fn(item) => {
                name != self.owner
                    && named(item.name())
                    && !gated(item, test_on)
                    && self.visible(item.visibility(), target, seen)
            }
            _ => false,
        }) {
            return true;
        }
        let uses = self.live_uses(target, seen);
        let (globs, named_uses): (Vec<&UsePath>, Vec<&UsePath>) = uses
            .iter()
            .partition(|use_path| use_path.path.ends_with("::*"));
        for use_path in named_uses {
            let (segments, through_self) = path_segments(use_path);
            let binds = match use_path.alias.as_deref() {
                Some(alias) => strip_raw(alias) == name,
                None => segments.last() == Some(&name),
            };
            let Some((terminal, prefix)) = segments.split_last() else {
                continue;
            };
            if !binds || through_self {
                continue;
            }
            if prefix.is_empty() {
                // `pub use other as scale;`: an item of this module.
                if use_path.alias.is_some() && *terminal != name {
                    return self.holds_twin(target, terminal, target);
                }
                continue;
            }
            // An explicit import of the name shadows every glob.
            return self
                .module_at(prefix, target.0, target.1)
                .is_some_and(|(file, stack)| self.holds_twin((&file, &stack), terminal, target));
        }
        // So does a function of the name, and an item or import of it
        // under a `cfg`, in the builds that keep it.
        if self.gated_use_binds(target.0, target.1, name)
            || items.iter().any(|item| match item {
                ast::Item::Fn(item) => named(item.name()),
                ast::Item::Static(item) => named(item.name()),
                ast::Item::Const(item) => named(item.name()),
                ast::Item::Struct(item) => {
                    named(item.name())
                        && !matches!(item.field_list(), Some(ast::FieldList::RecordFieldList(_)))
                }
                _ => false,
            })
        {
            return false;
        }
        globs.into_iter().any(|use_path| {
            let (segments, _) = path_segments(use_path);
            segments
                .strip_suffix(&["*"])
                .and_then(|prefix| self.module_at(prefix, target.0, target.1))
                .filter(|found| found.0 != target.0 || found.1 != target.1)
                .is_some_and(|(file, stack)| self.holds_twin((&file, &stack), name, target))
        })
    }

    /// The direct items of every module spelled `stack` in `file`.
    fn items(&self, file: &Path, stack: &[String]) -> Vec<ast::Item> {
        module_items(self.index, file, stack)
    }

    /// Whether module `stack` of `file` declares `mod name` that
    /// `viewer` sees.
    fn declares_module_seen(
        &self,
        file: &Path,
        stack: &[String],
        name: &str,
        viewer: Option<Place<'_>>,
    ) -> bool {
        let test_on = self.test_on((file, stack), viewer);
        self.items(file, stack).iter().any(|item| match item {
            ast::Item::Module(module) => {
                module
                    .name()
                    .is_some_and(|found| strip_raw(found.text()) == name)
                    // A module some build drops is not read.
                    && !gated(module, test_on)
                    && !module
                        .item_list()
                        .is_some_and(|list| gated(&list, test_on))
                    && self.visible(module.visibility(), (file, stack), viewer)
            }
            _ => false,
        })
    }

    fn declares_module(&self, file: &Path, stack: &[String], name: &str) -> bool {
        self.declares_module_seen(file, stack, name, None)
    }

    /// The imports of module `target` that no `cfg` can drop and that
    /// `viewer` sees.
    fn live_uses(&self, target: Place<'_>, viewer: Option<Place<'_>>) -> Vec<UsePath> {
        let test_on = self.test_on(target, viewer);
        self.items(target.0, target.1)
            .iter()
            .filter_map(|item| match item {
                ast::Item::Use(item)
                    if !gated(item, test_on) && self.visible(item.visibility(), target, viewer) =>
                {
                    Some(flattened_use_paths(&item.syntax().text().to_string()))
                }
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Whether module `stack` of `file` declares `mod name` under a
    /// `cfg`.
    fn gated_module(&self, file: &Path, stack: &[String], name: &str) -> bool {
        self.items(file, stack).iter().any(|item| match item {
            ast::Item::Module(module) => {
                gated(module, false)
                    && module
                        .name()
                        .is_some_and(|found| strip_raw(found.text()) == name)
            }
            _ => false,
        })
    }

    /// Whether a `use` under a `cfg` in module `stack` of `file` binds
    /// `name`.
    fn gated_use_binds(&self, file: &Path, stack: &[String], name: &str) -> bool {
        self.items(file, stack).iter().any(|item| match item {
            ast::Item::Use(item) if gated(item, false) => {
                flattened_use_paths(&item.syntax().text().to_string())
                    .iter()
                    .any(|use_path| {
                        let (segments, _) = path_segments(use_path);
                        match use_path.alias.as_deref() {
                            Some(alias) => strip_raw(alias) == name,
                            None => segments.last() == Some(&name),
                        }
                    })
            }
            _ => false,
        })
    }

    /// What `uses`, written in module `stack` of `file`, make of the
    /// library's name.
    fn uses_rebind(&self, uses: &[UsePath], file: &Path, stack: &[String]) -> Rebound {
        for use_path in uses {
            if use_path.path.ends_with("::*") {
                continue;
            }
            let (segments, through_self) = path_segments(use_path);
            let raw_alias = use_path
                .alias
                .as_deref()
                .is_some_and(|alias| alias.starts_with("r#"));
            let binds = match use_path.alias.as_deref() {
                // The plain spelling of a rename is refused before this
                // reading; only its raw spelling arrives here.
                Some(alias) => raw_alias && strip_raw(alias) == self.first,
                None => segments.len() > 1 && segments.last() == Some(&self.first),
            };
            if !binds {
                continue;
            }
            if segments.as_slice() == [self.first] {
                // `use fx as r#fx;`: still the library.
                continue;
            }
            match self.path_module(&segments, file, stack) {
                Some(Some((target_file, target_stack))) => {
                    return Rebound::Module(target_file, target_stack);
                }
                // Another crate under the name (`use helper as r#fx;`).
                Some(None) if segments.len() == 1 => return Rebound::Foreign,
                // The path ends in this workspace at something that is no
                // module this reading finds.
                Some(None) => {}
                // `use a::b::{self}` imports a module or a type, never a
                // value; a raw alias of another crate's item is not shown
                // to be a value.
                None if through_self || raw_alias => return Rebound::Foreign,
                // A plain path through another crate stays unread.
                None => {}
            }
        }
        Rebound::No
    }

    /// The module a whole path names from module `stack` of `file`:
    /// `Some(Some(..))` a module, `Some(None)` a path that stays in this
    /// workspace and ends at no module, `None` a path that leaves it.
    fn path_module(
        &self,
        segments: &[&str],
        file: &Path,
        stack: &[String],
    ) -> Option<Option<(PathBuf, Vec<String>)>> {
        let (terminal, prefix) = segments.split_last()?;
        if prefix.is_empty() {
            return Some(self.module_named(file, stack, terminal, None));
        }
        let (target_file, target_stack) = self.module_at(prefix, file, stack)?;
        let viewer = self.seen_from((&target_file, &target_stack), (file, stack));
        Some(self.module_named(&target_file, &target_stack, terminal, viewer))
    }

    /// The workspace module `prefix` names from module `stack` of `file`;
    /// `None` for a path through another crate.
    fn module_at(
        &self,
        prefix: &[&str],
        file: &Path,
        stack: &[String],
    ) -> Option<(PathBuf, Vec<String>)> {
        if self.steps.get() > MAX_STEPS {
            return None;
        }
        let (head, rest) = prefix.split_first()?;
        let (mut at, rest): ((PathBuf, Vec<String>), Vec<&str>) = match *head {
            // A file several targets mount has several crate roots.
            "crate" if self.mounted_more_than_once(file, 8) => return None,
            "crate" => ((composed_root(file, self.index), Vec::new()), rest.to_vec()),
            "self" | "super" => {
                let (file, stack, rest) =
                    pop_super_across_files(self.index, self.syntax, file, stack, head, rest)?;
                ((file, stack), rest)
            }
            _ => (
                self.module_named(file, stack, head, None).or_else(|| {
                    (*head == self.first)
                        .then(|| (composed_root(self.owner_file, self.index), Vec::new()))
                })?,
                rest.to_vec(),
            ),
        };
        for segment in rest {
            let viewer = self.seen_from((&at.0, &at.1), (file, stack));
            at = self.module_named(&at.0, &at.1, segment, viewer)?;
        }
        Some(at)
    }

    /// The module named `name` in module `stack` of `file`: a child
    /// module, or one an import or, failing that, a glob there brings in,
    /// as `viewer` sees the module.
    fn module_named(
        &self,
        file: &Path,
        stack: &[String],
        name: &str,
        viewer: Option<Place<'_>>,
    ) -> Option<(PathBuf, Vec<String>)> {
        let key = question((file, stack), name, viewer);
        if let Some(known) = self.modules.borrow().get(&key) {
            return known.clone();
        }
        if !self.step() {
            return None;
        }
        self.modules.borrow_mut().insert(key.clone(), None);
        let found = self.module_named_uncached(file, stack, name, viewer);
        self.modules.borrow_mut().insert(key, found.clone());
        found
    }

    fn module_named_uncached(
        &self,
        file: &Path,
        stack: &[String],
        name: &str,
        viewer: Option<Place<'_>>,
    ) -> Option<(PathBuf, Vec<String>)> {
        if self.declares_module_seen(file, stack, name, viewer) {
            return self.child_module(file, stack, name);
        }
        let uses = self.live_uses((file, stack), viewer);
        let mut explicit = false;
        for use_path in &uses {
            let (segments, _) = path_segments(use_path);
            if segments.last() == Some(&"*") {
                continue;
            }
            let binds = match use_path.alias.as_deref() {
                Some(alias) => strip_raw(alias) == name,
                None => segments.last() == Some(&name),
            };
            // `use name::..::name;` starts at the outer `name`, a crate.
            let from_itself = segments.len() > 1 && segments[0] == name;
            if !binds {
                continue;
            }
            explicit = true;
            if from_itself || (segments.len() == 1 && use_path.alias.is_none()) {
                continue;
            }
            if let Some(Some(found)) = self.path_module(&segments, file, stack) {
                return Some(found);
            }
        }
        if explicit
            || self.gated_use_binds(file, stack, name)
            || self.gated_module(file, stack, name)
        {
            // The name is taken by an import or a module this reading
            // does not enter, or that some build drops.
            return None;
        }
        // An explicit import shadows a glob.
        uses.iter().find_map(|use_path| {
            let (segments, _) = path_segments(use_path);
            let prefix = segments.strip_suffix(&["*"])?;
            let target = self
                .module_at(prefix, file, stack)
                .filter(|target| target.0 != file || target.1 != stack)?;
            // What a glob re-exports is what the first viewer may see.
            let viewer = viewer.or(self.seen_from((&target.0, &target.1), (file, stack)));
            self.module_named(&target.0, &target.1, name, viewer)
        })
    }
}

/// Whether `file` holds, among its top-level items and under no `cfg`,
/// `extern crate <other> as first;` for a crate other than `first`
/// itself or `self`.
fn extern_crate_renames_to(index: &RustIndex, file: &Path, first: &str) -> bool {
    let Some(facts) = index.files().get(file) else {
        return false;
    };
    let source = &facts.data().source;
    if !source.contains("extern") || !source.contains(first) {
        return false;
    }
    let Some(tree) = index
        .source_syntax
        .get(index, file)
        .and_then(|syntax| syntax.tree())
    else {
        return false;
    };
    tree.items().any(|item| match item {
        ast::Item::ExternCrate(item) => {
            !gated(&item, true)
                && item
                    .rename()
                    .and_then(|rename| rename.name())
                    .is_some_and(|alias| strip_raw(alias.text()) == first)
                && item.name_ref().is_some_and(|krate| {
                    let krate = krate.text();
                    let krate = strip_raw(krate);
                    krate != "self" && krate != first
                })
        }
        _ => false,
    })
}
