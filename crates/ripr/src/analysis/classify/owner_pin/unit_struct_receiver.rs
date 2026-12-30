//! #21449: a bare unit-struct name in a test resolves from the test's module
//! scope, not from a workspace-wide spellings scan.

use super::{
    beside_owner_type::{compact, conditional_use_may_bind},
    *,
};
use crate::analysis::classify::macro_item_names;

#[derive(Clone, Debug)]
struct DeclaringSite {
    file: PathBuf,
    stack: Vec<String>,
}

pub(super) fn names_only_the_unit_struct(
    name: &str,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    if PRELUDE_VALUES.contains(&name) {
        return false;
    }
    let Some(file_facts) = index.files().get(&test.file) else {
        return false;
    };
    let test_source = file_facts.data().source.as_ref();
    let Some(scopes) = syntax.file_scopes(index, &test.file) else {
        return false;
    };
    if test.generated.is_some() || scopes.test_sits_in_another_fn(test_source, test) {
        return false;
    }
    let Some(scope) = scopes.scope_of_test(test_source, test) else {
        return false;
    };
    if scope_has_item_position_macro_risk(scope, &test.file, index)
        || conditional_use_may_bind(scope, name, index, &test.file)
    {
        return false;
    }
    let masked_body = mask_comments_and_strings(&test.body);
    if body_defines_value_twin(&test.body, name)
        || enum_variant_name_is_rebound(&masked_body, name)
        || destructure_field_renames_name(&masked_body, name)
    {
        return false;
    }
    let body_uses = flattened_use_paths(&test.body);
    let (body_bindings, body_globs) = partition_name_uses(&body_uses, name);
    if !body_bindings.is_empty() || !body_globs.is_empty() {
        return false;
    }
    let masked_test = mask_comments_and_strings(test_source);
    let module_text = scopes.text_without_child_modules(scope, &masked_test);
    if !module_scope_declares_unit_struct(name, module_text.as_str())
        && enum_variant_name_is_rebound(&module_text, name)
    {
        return false;
    }
    let Some(site) = declaring_site(name, scope, &test.file, test_source, &scopes, index, syntax)
    else {
        return false;
    };
    !scope_import_or_twin_blocks_name(name, scope, module_text.as_str())
        && scope_chain_safe(name, test, scope, &site, index, syntax)
        && declaring_site_is_unit_struct(name, &site, index, syntax)
        && declaring_file_spellings_safe(name, &site, index, syntax)
}

/// #8782: `let binding = Name` may use a cross-file unit struct only when the
/// declaring site is in the test's own file. Bare `Name` paths after a scoped
/// import still use [`names_only_the_unit_struct`].
pub(super) fn unit_struct_let_initializer_value(
    name: &str,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    if !names_only_the_unit_struct(name, test, index, syntax) {
        return false;
    }
    let Some(file_facts) = index.files().get(&test.file) else {
        return false;
    };
    let test_source = file_facts.data().source.as_ref();
    let Some(scopes) = syntax.file_scopes(index, &test.file) else {
        return false;
    };
    let Some(scope) = scopes.scope_of_test(test_source, test) else {
        return false;
    };
    let Some(site) = declaring_site(name, scope, &test.file, test_source, &scopes, index, syntax)
    else {
        return false;
    };
    site.file == test.file
}

fn scope_import_or_twin_blocks_name(name: &str, scope: &ModuleScope, module_text: &str) -> bool {
    let (bindings, globs) = partition_name_uses(&scope.uses, name);
    if module_scope_declares_unit_struct(name, module_text) {
        return !bindings.is_empty() || !globs.is_empty();
    }
    scope.has_twin(name) || bindings.len() > 1
}

fn declaring_site(
    name: &str,
    scope: &ModuleScope,
    test_file: &Path,
    test_source: &str,
    scopes: &FileScopes,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<DeclaringSite> {
    let module_text = scopes.text_without_child_modules(scope, test_source);
    if module_scope_declares_unit_struct(name, &module_text) {
        return Some(DeclaringSite {
            file: test_file.to_path_buf(),
            stack: scope.stack.clone(),
        });
    }
    let (bindings, globs) = partition_name_uses(&scope.uses, name);
    let super_named_binding = bindings.iter().find(|binding| {
        binding.alias.is_none() && compact(&binding.path) == format!("super::{name}")
    });
    if super_named_binding.is_some() {
        if bindings.len() > 1 || !globs.is_empty() {
            return None;
        }
        return parent_declaring_site(test_file, scope, scopes, index, syntax);
    }
    if let [binding] = bindings.as_slice() {
        if !globs.is_empty() || binding.alias.is_some() {
            return None;
        }
        return resolve_crate_import_site(
            name,
            binding,
            scope,
            test_file,
            test_source,
            index,
            syntax,
        );
    }
    if !bindings.is_empty() {
        return None;
    }
    let super_glob = globs
        .iter()
        .any(|glob| glob.alias.is_none() && compact(&glob.path) == "super::*");
    if !super_glob {
        return None;
    }
    parent_declaring_site(test_file, scope, scopes, index, syntax)
}

fn parent_declaring_site(
    test_file: &Path,
    scope: &ModuleScope,
    scopes: &FileScopes,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<DeclaringSite> {
    if let Some(parent) = parent_stack(&scope.stack) {
        return scopes
            .scope_with_stack(&parent)
            .map(|parent_scope| DeclaringSite {
                file: test_file.to_path_buf(),
                stack: parent_scope.stack.clone(),
            });
    }
    let mut file = test_file.to_path_buf();
    let mut stack = scope.stack.clone();
    climb_one_level(index, syntax, &mut file, &mut stack)?;
    Some(DeclaringSite { file, stack })
}

fn parent_stack(stack: &[String]) -> Option<Vec<String>> {
    stack.split_last().map(|(_, parent)| parent.to_vec())
}

fn module_scope_declares_unit_struct(name: &str, module_text: &str) -> bool {
    let masked = mask_comments_and_strings(module_text);
    declares_unit_struct_masked(&masked, name)
}

fn declares_unit_struct_masked(masked: &str, name: &str) -> bool {
    let needle = format!("struct {name}");
    masked.match_indices(&needle).any(|(at, _)| {
        ident_boundary(masked, at, at + needle.len())
            && masked[at + needle.len()..].trim_start().starts_with(';')
            && !masked[at + needle.len()..].trim_start().starts_with('<')
    })
}

fn ident_boundary(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        && !after.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn resolve_crate_import_site(
    name: &str,
    binding: &UsePath,
    scope: &ModuleScope,
    test_file: &Path,
    test_source: &str,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<DeclaringSite> {
    let (first, middle) = split_binding_use(binding, name)?;
    let context = ScopeContext {
        file: test_file,
        source: test_source,
        stack: &scope.stack,
    };
    let mut candidates = Vec::new();
    for root in library_roots_for_segment(test_file, first, index) {
        if let Some((file, stack)) =
            resolve_import_prefix(&root, first, &middle, context, index, syntax, 0)
        {
            candidates.push(DeclaringSite { file, stack });
        }
    }
    match candidates.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

fn library_roots_for_segment(test_file: &Path, segment: &str, index: &RustIndex) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = index
        .declared_crate_roots
        .iter()
        .filter(|root| segment_names_library(test_file, segment, root, index))
        .cloned()
        .collect();
    if roots.is_empty() {
        for (path, _) in index.files().iter() {
            if path.file_name().is_some_and(|name| name == "lib.rs")
                && segment_names_library(test_file, segment, path, index)
            {
                roots.push(path.clone());
            }
        }
    }
    if roots.is_empty() && !index.member_crates.has_manifest_root() {
        let test_root = composed_root(test_file, index);
        if crate_names_package(segment, &index.package_names)
            && segment_names_library(test_file, segment, &test_root, index)
        {
            roots.push(test_root);
        }
    }
    roots
}

fn segment_names_library(
    test_file: &Path,
    segment: &str,
    library_root: &Path,
    index: &RustIndex,
) -> bool {
    let test_source = index
        .files()
        .get(test_file)
        .map(|facts| facts.data().source.as_ref())
        .unwrap_or("");
    if segment.is_empty() || file_renames_to(test_source, segment) {
        return false;
    }
    if matches!(segment, "crate" | "self" | "super") {
        return composed_root(test_file, index) == *library_root;
    }
    index
        .member_crates
        .test_import_names(test_file, library_root, false)
        .iter()
        .any(|import_name| import_name == segment)
        || (!index.member_crates.has_manifest_root()
            && crate_names_package(segment, &index.package_names)
            && (composed_root(test_file, index) == *library_root
                || library_root
                    .file_name()
                    .is_some_and(|name| name == "lib.rs")))
}

fn resolve_import_prefix(
    library_root: &Path,
    first: &str,
    segments: &[&str],
    scope: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    depth: u32,
) -> Option<(PathBuf, Vec<String>)> {
    match first {
        "self" | "super" => {
            let (file, stack, rest) =
                pop_super_across_files(index, syntax, scope.file, scope.stack, first, segments)?;
            walk_module_segments(index, syntax, &file, &stack, &rest, depth)
        }
        "crate" => {
            if composed_root(scope.file, index) != *library_root {
                return None;
            }
            walk_module_segments(index, syntax, library_root, &[], segments, depth)
        }
        _ if segment_names_library(scope.file, first, library_root, index) => {
            walk_module_segments(index, syntax, library_root, &[], segments, depth)
        }
        _ => None,
    }
}

const MODULE_WALK_DEPTH_LIMIT: u32 = 32;

fn walk_module_segments(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    file: &Path,
    stack: &[String],
    segments: &[&str],
    depth: u32,
) -> Option<(PathBuf, Vec<String>)> {
    if depth > MODULE_WALK_DEPTH_LIMIT {
        return None;
    }
    let mut file = file.to_path_buf();
    let mut stack = stack.to_vec();
    for segment in segments {
        let source = index.files().get(&file)?.data().source.as_ref();
        let scopes = syntax.file_scopes(index, &file)?;
        let mut child = stack.clone();
        child.push((*segment).to_string());
        if scopes.scope_with_stack(&child).is_some() {
            stack = child;
            continue;
        }
        let key = (file.clone(), segment.to_string());
        if let Some(Some(next)) = syntax.mod_children(index).get(&key) {
            file = next.clone();
            stack.clear();
            continue;
        }
        let parent_scope = ScopeContext {
            file: &file,
            source,
            stack: &stack,
        };
        let (next_file, next_stack) =
            follow_one_module_reexport(segment, parent_scope, index, syntax, depth + 1)?;
        file = next_file;
        stack = next_stack;
    }
    Some((file, stack))
}

fn follow_one_module_reexport(
    segment: &str,
    parent_scope: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    depth: u32,
) -> Option<(PathBuf, Vec<String>)> {
    if depth > MODULE_WALK_DEPTH_LIMIT {
        return None;
    }
    let scopes = syntax.file_scopes(index, parent_scope.file)?;
    let module = scopes.scope_with_stack(parent_scope.stack)?;
    let reexports: Vec<&UsePath> = module
        .uses
        .iter()
        .filter(|use_path| {
            use_path.alias.is_none()
                && !use_path.path.contains('*')
                && split_binding_use(use_path, segment).is_some()
        })
        .collect();
    if reexports.len() != 1 {
        return None;
    }
    let use_path = reexports[0];
    let stripped = use_path.path.strip_prefix("::").unwrap_or(&use_path.path);
    let module_segments: Vec<&str> = stripped.split("::").map(strip_raw).collect();
    if module_segments.last().copied() != Some(segment) {
        return None;
    }
    let [first, rest @ ..] = module_segments.as_slice() else {
        return None;
    };
    let library_root = composed_root(parent_scope.file, index);
    if use_path.path.starts_with("::") {
        return resolve_import_prefix(
            &library_root,
            first,
            rest,
            ScopeContext {
                file: &library_root,
                source: index.files().get(&library_root)?.data().source.as_ref(),
                stack: &[],
            },
            index,
            syntax,
            depth,
        );
    }
    if let Some((file, stack)) =
        local_module_child(parent_scope.file, parent_scope.stack, first, index, syntax)
    {
        return walk_module_segments(index, syntax, &file, &stack, rest, depth);
    }
    resolve_import_prefix(
        &library_root,
        first,
        rest,
        parent_scope,
        index,
        syntax,
        depth,
    )
}

fn local_module_child(
    file: &Path,
    stack: &[String],
    segment: &str,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<(PathBuf, Vec<String>)> {
    let scopes = syntax.file_scopes(index, file)?;
    let mut child = stack.to_vec();
    child.push(segment.to_string());
    if scopes.scope_with_stack(&child).is_some() {
        return Some((file.to_path_buf(), child));
    }
    let key = (file.to_path_buf(), segment.to_string());
    syntax
        .mod_children(index)
        .get(&key)
        .and_then(|next| Some((next.clone()?, Vec::new())))
}

fn declaring_site_is_unit_struct(
    name: &str,
    site: &DeclaringSite,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(facts) = index.files().get(&site.file) else {
        return false;
    };
    if file_renames_to(&facts.source, name) || file_aliases_type(&facts.source, name) {
        return false;
    }
    let Some(scopes) = syntax.file_scopes(index, &site.file) else {
        return false;
    };
    let Some(scope) = scopes.scope_with_stack(&site.stack) else {
        return false;
    };
    let module_text = scopes.text_without_child_modules(scope, &facts.source);
    let masked = mask_comments_and_strings(&module_text);
    declares_unit_struct_masked(&masked, name) && !generic_unit_struct_also_spelled(&masked, name)
}

fn generic_unit_struct_also_spelled(masked: &str, name: &str) -> bool {
    masked.contains(&format!("struct {name}<"))
}

fn scope_chain_safe(
    name: &str,
    _test: &TestSummary,
    test_scope: &ModuleScope,
    site: &DeclaringSite,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let test_source = index
        .files()
        .get(&_test.file)
        .map(|facts| facts.data().source.as_ref())
        .unwrap_or("");
    let test_scope_ctx = ScopeContext {
        file: &_test.file,
        source: test_source,
        stack: &test_scope.stack,
    };
    if !scope_local_environment_safe(name, test_scope_ctx, index, syntax) {
        return false;
    }
    if site.file == _test.file && site.stack == test_scope.stack {
        return true;
    }
    let Some(source) = index
        .files()
        .get(&site.file)
        .map(|facts| facts.data().source.as_ref())
    else {
        return false;
    };
    let declaring_ctx = ScopeContext {
        file: &site.file,
        source,
        stack: &site.stack,
    };
    scope_local_environment_safe(name, declaring_ctx, index, syntax)
}

fn scope_local_environment_safe(
    name: &str,
    scope: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(scopes) = syntax.file_scopes(index, scope.file) else {
        return false;
    };
    let Some(module) = scopes.scope_with_stack(scope.stack) else {
        return false;
    };
    if scope_has_item_position_macro_risk(module, scope.file, index) {
        return false;
    }
    let module_text = scopes.text_without_child_modules(module, scope.source);
    let masked = mask_comments_and_strings(&module_text);
    if masked.contains("macro_rules") {
        let compact = without_rust_whitespace(&masked);
        if compact.contains(":ident") || compact.contains(":tt") {
            return false;
        }
        if whole_word_offsets(&masked, name)
            .iter()
            .any(|offset| macro_def_spells_name(&masked, *offset, name))
        {
            return false;
        }
    }
    if masked.contains("include") || masked.contains("path") {
        let compact = without_rust_whitespace(&masked);
        if compact.contains("include!")
            || compact.contains("#[path")
            || compact.contains("#[r#path")
        {
            return false;
        }
    }
    let modules = module_names_in_text(&masked);
    if glob_reaches_outside(&masked, &modules) {
        return false;
    }
    !macro_item_names::file_has_non_local_defining_macro_invocation(scope.source)
}

fn scope_has_item_position_macro_risk(scope: &ModuleScope, file: &Path, index: &RustIndex) -> bool {
    if scope.macro_args.iter().any(|(_, text)| !text.is_empty()) {
        return true;
    }
    index.files().get(file).is_some_and(|facts| {
        macro_item_names::file_has_non_local_defining_macro_invocation(&facts.source)
    })
}

fn macro_def_spells_name(masked: &str, offset: usize, name: &str) -> bool {
    let before = masked[..offset].trim_end();
    before.ends_with("struct") && starts_with_word(masked[offset..].trim_start(), name)
}

fn module_names_in_text(masked: &str) -> BTreeSet<String> {
    let mut modules = BTreeSet::new();
    for offset in whole_word_offsets(masked, "mod") {
        let rest = masked[offset + "mod".len()..].trim_start();
        let rest = rest.strip_prefix("r#").unwrap_or(rest);
        let end = rest
            .find(|character: char| {
                !(crate::analysis::is_name_letter(character) || character == '_')
            })
            .unwrap_or(rest.len());
        if end > 0 {
            modules.insert(rest[..end].to_string());
        }
    }
    modules
}

fn declaring_file_spellings_safe(
    name: &str,
    site: &DeclaringSite,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(facts) = index.files().get(&site.file) else {
        return false;
    };
    let Some(scopes) = syntax.file_scopes(index, &site.file) else {
        return false;
    };
    let Some(scope) = scopes.scope_with_stack(&site.stack) else {
        return false;
    };
    let module_text = scopes.text_without_child_modules(scope, &facts.source);
    let masked = mask_comments_and_strings(&module_text);
    if !masked.contains(name) {
        return declares_unit_struct_masked(&masked, name);
    }
    let mut declared_in_site_module = 0usize;
    for offset in whole_word_offsets(&masked, name) {
        let before = masked[..offset].trim_end();
        let after = masked[offset + name.len()..].trim_start();
        let word_start = before
            .char_indices()
            .rev()
            .find(|&(_, character)| {
                !(crate::analysis::is_name_letter(character)
                    || character == '_'
                    || !character.is_ascii())
            })
            .map_or(0, |(position, character)| position + character.len_utf8());
        let word = &before[word_start..];
        let item_end = after.starts_with('{') || starts_with_word(after, "where");
        let inert = match word {
            "struct" if after.starts_with(';') => {
                declared_in_site_module += 1;
                true
            }
            "impl" | "for" => item_end,
            "" => {
                (after.starts_with('.') && !after.starts_with(".."))
                    || (before.ends_with('=')
                        && !before.ends_with("==")
                        && !before.ends_with("!=")
                        && !before.ends_with("<=")
                        && !before.ends_with(">=")
                        && after.starts_with(';'))
                    || (before
                        .strip_suffix('(')
                        .is_some_and(|call| call.trim_end().ends_with("Box::new"))
                        && after.starts_with(')'))
            }
            _ => false,
        };
        if !inert {
            let unplaced = [offset];
            if !named_use::all_only_use(&module_text, name, &unplaced) {
                return false;
            }
        }
    }
    declared_in_site_module == 1
}
