//! #23021: whether the names in a function and in the test that notices its
//! change mean what the run on both versions took them for.
//!
//! The run gives a credit away when it reads two values where the program has
//! one, so a doubt about any name refuses. These questions read the files of the
//! workspace, and are asked last, about a finding that would be credited.

use super::{
    FunctionSummary, ProbeContext, TestSummary, contains_as_whole_word, mask_comments_and_strings,
};
use crate::analysis::facts::FunctionImplContext;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasModuleItem, HasName},
};
use std::collections::BTreeSet;

/// Types of the prelude and the language that the run reads by name.
const READ_BY_NAME: &[&str] = &[
    "String", "Vec", "Option", "Result", "Box", "Rc", "Arc", "Cow", "HashMap", "HashSet",
    "BTreeMap", "BTreeSet", "VecDeque", "Duration", "ToString", "Default", "From", "Into",
    "Iterator", "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16",
    "i32", "i64", "i128", "isize", "f32", "f64",
];

/// Attributes that leave the type below them as it is written.
const PLAIN_ATTRIBUTES: &[&str] = &[
    "derive",
    "doc",
    "allow",
    "expect",
    "warn",
    "deny",
    "repr",
    "non_exhaustive",
    "must_use",
    "deprecated",
];

/// Whether nothing in the workspace or the diff gives a name of the function or
/// of the test another meaning, and nothing in the test fails it on both versions.
pub(super) fn names_are_settled(
    context: &ProbeContext<'_>,
    owner: &FunctionSummary,
    old_owner: &str,
    test: &TestSummary,
    holds_now: bool,
) -> bool {
    let texts = [&owner.body, old_owner, &test.body].map(mask_comments_and_strings);
    let words: BTreeSet<&str> = texts.iter().flat_map(|text| words_of(text)).collect();
    may_pass(test, &owner.name, &words, holds_now)
        && !converts_to_another_type(owner, &words)
        // A bare call of an `async fn` gives a future.
        && (crate::analysis::classify::function_declaration_is_async(owner, context.index)
            == Some(false)
            || texts[2].contains(".await"))
        && !the_diff_moves_a_name(context, owner, test, &words)
        && context.index.files().iter().all(|(path, facts)| {
            let source = facts.data().source.as_ref();
            let is_read = path == &owner.file || path == &test.file;
            !gives_a_name_away(source, &words, owner)
                && !takes_names_from_outside(context, source, is_read, &words, owner)
        })
}

fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
}

/// Whether nothing else in the test ends it: `exit(0)`, a function of its own
/// that panics, or, where the assertion fails on the current version and no run
/// of the test shows that it can pass, a statement that panics whatever the
/// version: `panic!("x");`, `owner(0).unwrap();`, `let _ = list[9];`.
fn may_pass(test: &TestSummary, owner: &str, words: &BTreeSet<&str>, holds_now: bool) -> bool {
    if ["exit", "abort"].iter().any(|word| words.contains(word)) {
        return false;
    }
    let Some(parse) = parse_clean_source_file(&test.body) else {
        return false;
    };
    let tree = parse.tree();
    let Some(body) = tree.items().find_map(|item| match item {
        ast::Item::Fn(test) => test.body()?.stmt_list(),
        _ => None,
    }) else {
        return false;
    };
    let a_function_panics = body
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .any(|inner| panics(&inner.syntax().text().to_string()));
    let last = body.tail_expr().map(|tail| tail.syntax().clone());
    let a_statement_panics = || {
        body.statements()
            .filter_map(|statement| match statement {
                ast::Stmt::ExprStmt(statement) => Some(statement.syntax().clone()),
                ast::Stmt::LetStmt(statement)
                    if matches!(statement.pat(), Some(ast::Pat::WildcardPat(_))) =>
                {
                    Some(statement.syntax().clone())
                }
                _ => None,
            })
            .chain(last)
            .any(|statement| {
                let text = statement.text().to_string();
                let text = text.trim_start();
                panics(text) && !text.contains(['{', '|'])
                    || (contains_as_whole_word(text, owner)
                        && !text.starts_with("assert")
                        && (text.contains(".unwrap") || text.contains(".expect")))
                    || (text.starts_with("let _")
                        && statement
                            .descendants()
                            .any(|node| ast::IndexExpr::can_cast(node.kind())))
            })
    };
    !a_function_panics && (holds_now || !a_statement_panics())
}

fn panics(text: &str) -> bool {
    ["panic!", "unreachable!", "todo!", "unimplemented!"]
        .iter()
        .any(|call| text.contains(call))
}

/// `"etc/".into()` for a `PathBuf` equals `"etc".into()`.
fn converts_to_another_type(owner: &FunctionSummary, words: &BTreeSet<&str>) -> bool {
    let signature = owner.body.split('{').next().unwrap_or_default();
    words.contains("into")
        && words_of(signature)
            .filter(|word| word.starts_with(char::is_uppercase))
            .any(|word| !READ_BY_NAME.contains(&word))
}

/// Whether the diff takes away an item that one of the words named, or changes
/// another function that one of them names.
fn the_diff_moves_a_name(
    context: &ProbeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    words: &BTreeSet<&str>,
) -> bool {
    let Some(files) = context.changed_files else {
        return true;
    };
    files.changed().iter().any(|file| {
        let outside_the_owner = |line: usize| {
            file.path != owner.file || !(owner.start_line..=owner.end_line).contains(&line)
        };
        let removed = || {
            file.removed_lines
                .iter()
                .filter(|removed| outside_the_owner(removed.new_side_line))
        };
        removed().any(|removed| {
            let text = mask_comments_and_strings(&removed.text);
            declares_one_of(&text, words) || contains_as_whole_word(&text, "impl")
        }) || context.index.functions().iter().any(|function| {
            function.file == file.path
                && words.contains(function.name.as_str())
                && (&function.name, &function.file) != (&owner.name, &owner.file)
                && (&function.name, &function.file) != (&test.name, &test.file)
                && removed().any(|removed| {
                    (function.start_line..=function.end_line).contains(&removed.new_side_line)
                })
        })
    })
}

/// Whether `text` holds an item's keyword in front of one of the words.
fn declares_one_of(text: &str, words: &BTreeSet<&str>) -> bool {
    let mut before = "";
    words_of(text).any(|word| {
        let declares = matches!(
            before,
            "const" | "static" | "type" | "struct" | "enum" | "trait" | "as"
        ) && words.contains(word)
            && !(before == "as"
                && !text.trim_start().starts_with("use")
                && !text.trim_start().starts_with("pub"));
        before = word;
        declares
    })
}

/// Whether a file gives a name of the language, the function's own name or its
/// type's name to something else.
fn gives_a_name_away(source: &str, words: &BTreeSet<&str>, owner: &FunctionSummary) -> bool {
    let self_type = match &owner.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
        _ => None,
    };
    let names_the_owner = contains_as_whole_word(source, &owner.name)
        || self_type.is_some_and(|of| contains_as_whole_word(source, of));
    let imports_a_read_name = source
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("use ") || line.starts_with("pub"))
        .any(|line| {
            words_of(line).any(|word| words.contains(word) && READ_BY_NAME.contains(&word))
                && line.contains("use ")
        });
    let declares_a_read_name = || {
        READ_BY_NAME
            .iter()
            .filter(|name| words.contains(*name))
            .any(|name| {
                ["struct", "enum", "union", "trait", "type"]
                    .iter()
                    .any(|item| source.contains(&format!("{item} {name}")))
            })
    };
    // Most files name none of these, and need no reading.
    if !names_the_owner && !imports_a_read_name && !declares_a_read_name() {
        return false;
    }
    let masked = mask_comments_and_strings(source);
    let read = |name: &str| words.contains(name) && READ_BY_NAME.contains(&name);
    let mut before = "";
    let is_given = words_of(&masked).any(|word| {
        let given = match before {
            "struct" | "enum" | "union" | "trait" => read(word),
            "type" => read(word) || Some(word) == self_type,
            "const" | "static" => word == owner.name,
            _ => false,
        };
        before = word;
        given
    });
    if is_given {
        return true;
    }
    if !names_the_owner && !imports_a_read_name {
        return false;
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        if let Some(import) = ast::Use::cast(node.clone()) {
            let text = import.syntax().text().to_string();
            let conditional = import
                .attrs()
                .any(|attribute| attribute.syntax().text().to_string().contains("cfg"));
            return conditional && contains_as_whole_word(&text, &owner.name)
                || import
                    .syntax()
                    .descendants()
                    .filter_map(ast::UseTree::cast)
                    .any(|tree| renames_a_read_name(&tree, &text, words, self_type));
        }
        if let Some(adt) = ast::Adt::cast(node.clone()) {
            return adt.name().map(|name| name.text().to_string()).as_deref() == self_type
                && self_type.is_some()
                && adt.attrs().any(|attribute| {
                    attribute
                        .simple_name()
                        .is_none_or(|name| !PLAIN_ATTRIBUTES.contains(&name.as_str()))
                })
                && adt
                    .attrs()
                    .next()
                    .and_then(|attribute| attribute.simple_name())
                    .is_none_or(|name| !PLAIN_ATTRIBUTES.contains(&name.as_str()));
        }
        writes_an_item(&node, owner, self_type)
    })
}

/// `use std::primitive::u8 as usize;`, `use crate::text::String;`, or an import
/// under the name of the owner's type.
fn renames_a_read_name(
    tree: &ast::UseTree,
    import: &str,
    words: &BTreeSet<&str>,
    self_type: Option<&str>,
) -> bool {
    let read = |name: &str| words.contains(name) && READ_BY_NAME.contains(&name);
    if let Some(name) = tree.rename().and_then(|rename| rename.name()) {
        let name = name.text();
        let name = name.trim_start_matches("r#");
        return read(name) || Some(name) == self_type;
    }
    let of_std = words_of(import)
        .find(|word| !matches!(*word, "pub" | "use" | "crate" | "super" | "self" | "in"))
        .is_some_and(|word| matches!(word, "std" | "core" | "alloc"));
    !of_std
        && tree.use_tree_list().is_none()
        && tree
            .path()
            .and_then(|path| path.segment()?.name_ref())
            .is_some_and(|name| read(&name.text()))
}

/// Whether a macro writes an item under the owner's name, or is given its
/// type's: `shadow!(Size);`.
fn writes_an_item(node: &SyntaxNode, owner: &FunctionSummary, self_type: Option<&str>) -> bool {
    if let Some(rules) = ast::MacroRules::cast(node.clone()) {
        return matches!(owner.impl_context, FunctionImplContext::Free)
            && rules
                .syntax()
                .text()
                .to_string()
                .contains(&format!("fn {}", owner.name));
    }
    let Some(call) = ast::MacroCall::cast(node.clone()) else {
        return false;
    };
    let stands_as_an_item = call.syntax().parent().is_some_and(|parent| {
        ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
    });
    let given = call.syntax().text().to_string();
    stands_as_an_item && self_type.is_some_and(|of| contains_as_whole_word(&given, of))
}

/// Whether the file imports the name of the owner's type from a crate that is
/// not read or, when it `is_read` as the owner's or the test's, every name of
/// one, or a trait of one that may give a number another `to_string`.
fn takes_names_from_outside(
    context: &ProbeContext<'_>,
    source: &str,
    is_read: bool,
    words: &BTreeSet<&str>,
    owner: &FunctionSummary,
) -> bool {
    let self_type = match &owner.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
        _ => None,
    };
    let names_the_type =
        |text: &str| self_type.is_some_and(|name| contains_as_whole_word(text, name));
    if !source.contains("use ") || !(is_read || names_the_type(source)) {
        return false;
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    let tree = parse.tree();
    let modules: BTreeSet<String> = tree
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter_map(|module| Some(module.name()?.text().to_string()))
        .collect();
    let is_known = |name: &str| {
        matches!(name, "std" | "core" | "alloc" | "crate" | "super" | "self")
            || modules.contains(name)
            || context.index.root_library_name.as_deref() == Some(name)
            || context.index.files().iter().any(|(path, _)| {
                path.components().any(|part| {
                    part.as_os_str().to_string_lossy().replace('-', "_") == name
                })
            })
            // A local type or an import of the file: `use Shape::*;`.
            || name.starts_with(char::is_uppercase)
    };
    tree.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter(|import| {
            let text = import.syntax().text().to_string();
            let from = text.split("use ").nth(1).unwrap_or_default();
            words_of(from).next().is_some_and(|name| !is_known(name))
        })
        .any(|import| {
            let text = import.syntax().text().to_string();
            names_the_type(&text)
                || is_read && text.contains('*')
                || (is_read
                    && words.contains("to_string")
                    && words_of(&text)
                        .filter(|word| word.starts_with(char::is_uppercase))
                        .any(|word| words_of(source).filter(|other| *other == word).count() < 2))
        })
}
