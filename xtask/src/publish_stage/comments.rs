//! Blank the comments no reader of the published crate can see (#20334).
//!
//! By December 2026 comment-only lines were more than a quarter of the
//! packaged `ripr` source and the crate was within 1.5% of the crates.io
//! upload limit. A build never reads a comment, and docs.rs renders only the
//! documentation of the public API, so the publish stage blanks:
//!
//! - every ordinary comment (`// ..`, `/* .. */`);
//! - an outer doc comment (`/// ..`, `/** .. */`) on an item or field that is
//!   not plainly `pub`, when no attribute on it, on any enclosing item, or on
//!   the type holding the field could hand the text to a macro.
//!
//! Module documentation (`//!`), documentation of `pub` items, of enum
//! variants, of trait items and trait implementations, and anything inside a
//! macro invocation are kept. A doc comment is an attribute, so the last rule
//! is conservative on purpose: only the derives and attributes listed below
//! are known not to read documentation.
//!
//! Every line break is kept, so line numbers in the published source equal
//! the repository's. The repository checkout keeps every comment.

use ra_ap_syntax::ast::{self, AstToken};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode};

/// Derives that never read an item's documentation.
const DOC_BLIND_DERIVES: &[&str] = &[
    "Debug",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Default",
    "Serialize",
    "Deserialize",
    "serde::Serialize",
    "serde::Deserialize",
];

/// Attributes that never read an item's documentation.
const DOC_BLIND_ATTRIBUTES: &[&str] = &[
    "allow",
    "cfg",
    "cfg_attr",
    "cold",
    "default",
    "deprecated",
    "doc",
    "expect",
    "inline",
    "must_use",
    "non_exhaustive",
    "repr",
    "serde",
    "track_caller",
    "warn",
];

/// `source` with the comments described in the module documentation blanked,
/// and how many comments that was. Source that does not parse, before or
/// after the edit, is an error rather than a guess.
pub(super) fn blank_unpublished_comments(source: &str) -> Result<(String, usize), String> {
    let parsed = SourceFile::parse(source, Edition::Edition2024);
    if let Some(error) = parsed.errors().first() {
        return Err(format!(
            "does not parse, so its comments are not blanked: {error}"
        ));
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for comment in parsed
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter_map(ast::Comment::cast)
    {
        if !is_blanked(&comment) {
            continue;
        }
        let range = comment.syntax().text_range();
        let text = comment.text();
        let breaks = text.matches('\n').count();
        let (start, replacement) = if comment.kind().shape.is_line() {
            // Nothing follows a line comment on its line: drop it with the
            // spacing before it.
            (
                preceding_blank_start(source, range.start().into()),
                String::new(),
            )
        } else if breaks == 0 {
            // `a/* .. */b` must not become `ab`.
            (usize::from(range.start()), " ".to_string())
        } else {
            (usize::from(range.start()), "\n".repeat(breaks))
        };
        edits.push((start, range.end().into(), replacement));
    }
    let blanked = edits.len();
    let mut text = source.to_string();
    for (start, end, replacement) in edits.iter().rev() {
        text.replace_range(*start..*end, replacement);
    }
    if blanked > 0 {
        let reparsed = SourceFile::parse(&text, Edition::Edition2024);
        if let Some(error) = reparsed.errors().first() {
            return Err(format!(
                "no longer parses after its comments were blanked: {error}"
            ));
        }
        if text.matches('\n').count() != source.matches('\n').count() {
            return Err("blanking its comments changed its line count".to_string());
        }
    }
    Ok((text, blanked))
}

/// The start of the run of spaces and tabs that ends at `at`.
fn preceding_blank_start(source: &str, at: usize) -> usize {
    let before = &source[..at];
    before.trim_end_matches([' ', '\t']).len()
}

fn is_blanked(comment: &ast::Comment) -> bool {
    match comment.kind().doc {
        None => true,
        Some(ast::CommentPlacement::Inner) => false,
        Some(ast::CommentPlacement::Outer) => comment
            .syntax()
            .parent()
            .is_some_and(|owner| is_unpublished_owner(&owner)),
    }
}

/// Whether `owner` is an item or field whose documentation docs.rs never
/// renders and no macro can read.
fn is_unpublished_owner(owner: &SyntaxNode) -> bool {
    let takes_visibility = matches!(
        owner.kind(),
        SyntaxKind::FN
            | SyntaxKind::STRUCT
            | SyntaxKind::ENUM
            | SyntaxKind::UNION
            | SyntaxKind::CONST
            | SyntaxKind::STATIC
            | SyntaxKind::TYPE_ALIAS
            | SyntaxKind::MODULE
            | SyntaxKind::TRAIT
            | SyntaxKind::RECORD_FIELD
            | SyntaxKind::TUPLE_FIELD
    );
    if !takes_visibility || is_plainly_public(owner) || is_trait_member(owner) {
        return false;
    }
    if !macro_visibility_attributes_are_doc_blind(owner) {
        return false;
    }
    // A field's documentation is also visible to the derives of its type,
    // and a field of an enum variant is as public as the enum.
    if matches!(
        owner.kind(),
        SyntaxKind::RECORD_FIELD | SyntaxKind::TUPLE_FIELD
    ) {
        return owner
            .ancestors()
            .skip(1)
            .find(|node| {
                matches!(
                    node.kind(),
                    SyntaxKind::VARIANT | SyntaxKind::STRUCT | SyntaxKind::UNION
                )
            })
            .is_some_and(|holder| {
                holder.kind() != SyntaxKind::VARIANT
                    && macro_visibility_attributes_are_doc_blind(&holder)
            });
    }
    true
}

/// Item kinds whose outer attributes can receive token trees that include
/// nested items and their doc comments.
fn carries_macro_visibility_attributes(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::FN
            | SyntaxKind::STRUCT
            | SyntaxKind::ENUM
            | SyntaxKind::UNION
            | SyntaxKind::CONST
            | SyntaxKind::STATIC
            | SyntaxKind::TYPE_ALIAS
            | SyntaxKind::MODULE
            | SyntaxKind::TRAIT
            | SyntaxKind::IMPL
    )
}

/// Every attribute on `owner` and on enclosing items that can pass inner tokens
/// to a macro must be doc-blind before an inner doc comment may be blanked.
fn macro_visibility_attributes_are_doc_blind(owner: &SyntaxNode) -> bool {
    owner
        .ancestors()
        .filter(|node| *node == *owner || carries_macro_visibility_attributes(node.kind()))
        .all(|node| attributes_are_doc_blind(&node))
}

fn is_plainly_public(owner: &SyntaxNode) -> bool {
    owner
        .children()
        .find(|child| child.kind() == SyntaxKind::VISIBILITY)
        .is_some_and(|visibility| visibility.text().to_string().trim() == "pub")
}

/// An item of a trait or of a trait implementation has no visibility of its
/// own: it is as public as the trait.
fn is_trait_member(owner: &SyntaxNode) -> bool {
    let Some(list) = owner
        .parent()
        .filter(|parent| parent.kind() == SyntaxKind::ASSOC_ITEM_LIST)
    else {
        return false;
    };
    list.parent().is_some_and(|holder| {
        holder.kind() == SyntaxKind::TRAIT
            || ast::Impl::cast(holder)
                .is_some_and(|implementation| implementation.trait_().is_some())
    })
}

fn attributes_are_doc_blind(node: &SyntaxNode) -> bool {
    node.children()
        .filter_map(ast::Attr::cast)
        .all(|attr| attribute_is_doc_blind(&attr))
}

fn attribute_is_doc_blind(attr: &ast::Attr) -> bool {
    let text: String = attr
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let Some(body) = text
        .strip_prefix("#[")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    attribute_body_is_doc_blind(body)
}

/// Whether one attribute body (the text between `#[` and `]`, whitespace
/// removed) cannot read doc comments.
///
/// `cfg_attr` is judged by what it applies: every attribute after its
/// predicate must itself be doc-blind, so a conditional derive or attribute
/// macro that reads docs keeps the item's docs.
fn attribute_body_is_doc_blind(body: &str) -> bool {
    let name = body.split(['(', '=']).next().unwrap_or(body);
    if name == "derive" {
        return body
            .strip_prefix("derive(")
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|names| {
                names
                    .split(',')
                    .filter(|name| !name.is_empty())
                    .all(|name| DOC_BLIND_DERIVES.contains(&name))
            });
    }
    if name == "cfg_attr" {
        return body
            .strip_prefix("cfg_attr(")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(top_level_arguments)
            .is_some_and(|arguments| {
                arguments
                    .iter()
                    .skip(1)
                    .all(|inner| attribute_body_is_doc_blind(inner))
            });
    }
    DOC_BLIND_ATTRIBUTES.contains(&name)
}

/// Split an argument list at its top-level commas, dropping an empty
/// trailing argument. `None` when the brackets do not balance.
fn top_level_arguments(list: &str) -> Option<Vec<&str>> {
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, ch) in list.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                arguments.push(&list[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    if start < list.len() {
        arguments.push(&list[start..]);
    }
    Some(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blanked(source: &str) -> Result<String, String> {
        blank_unpublished_comments(source).map(|(text, _)| text)
    }

    #[test]
    fn ordinary_comments_go_and_every_line_stays() -> Result<(), String> {
        let source = "// header\nfn a() {\n    // inside\n    let x = 1; // trailing\n    /* block\n       two */\n    let y = x /* mid */ + 1;\n}\n";
        let (text, count) = blank_unpublished_comments(source)?;
        assert_eq!(count, 5);
        assert_eq!(
            text,
            "\nfn a() {\n\n    let x = 1;\n    \n\n    let y = x   + 1;\n}\n"
        );
        Ok(())
    }

    #[test]
    fn comment_text_inside_strings_is_code() -> Result<(), String> {
        let source = "const A: &str = \"// not a comment\";\nconst B: &str = r#\"\n// still not\n/// nor this\n\"#;\n";
        assert_eq!(blanked(source)?, source);
        Ok(())
    }

    #[test]
    fn public_api_documentation_is_kept() -> Result<(), String> {
        let source = "//! Crate docs.\n\n/// Public function.\npub fn shown() {}\n\n/// Public type.\npub struct Shown {\n    /// Public field.\n    pub field: u8,\n}\n\n/// Public enum.\npub enum Kind {\n    /// A variant.\n    One,\n    /// A variant with fields.\n    Two {\n        /// A variant field has the enum's visibility.\n        field: u8,\n    },\n    /// A tuple variant.\n    Three(\n        /// Its field.\n        u8,\n    ),\n}\n\n/// Public trait.\npub trait Speak {\n    /// A trait method.\n    fn speak(&self);\n}\n\nimpl Speak for Shown {\n    /// An implementation note rustdoc shows.\n    fn speak(&self) {}\n}\n";
        assert_eq!(blanked(source)?, source);
        Ok(())
    }

    #[test]
    fn documentation_of_private_items_and_fields_goes() -> Result<(), String> {
        let source = "/// Private helper.\nfn hidden() {}\n\n/// Crate-visible.\npub(crate) struct Inner {\n    /// Private field.\n    field: u8,\n}\n\nimpl Inner {\n    /// Private method.\n    fn get(&self) -> u8 {\n        self.field\n    }\n}\n";
        assert_eq!(
            blanked(source)?,
            "\nfn hidden() {}\n\n\npub(crate) struct Inner {\n\n    field: u8,\n}\n\nimpl Inner {\n\n    fn get(&self) -> u8 {\n        self.field\n    }\n}\n"
        );
        Ok(())
    }

    #[test]
    fn documentation_a_macro_could_read_is_kept() -> Result<(), String> {
        // An unknown derive or attribute may turn documentation into data
        // (help text, schema descriptions), on the item and on its fields.
        let source = "/// Read by the derive.\n#[derive(Debug, Describe)]\nstruct Described {\n    /// Read by the derive too.\n    field: u8,\n}\n\n/// Read by the attribute macro.\n#[tool]\nfn handler() {}\n\nlocal! {\n    /// Passed to the macro as an attribute.\n    fn generated() {}\n}\n";
        assert_eq!(blanked(source)?, source);
        Ok(())
    }

    #[test]
    fn known_derives_do_not_keep_private_documentation() -> Result<(), String> {
        let source = "/// Private.\n#[derive(Debug, Clone, serde::Serialize)]\n#[serde(rename_all = \"snake_case\")]\nstruct Plain {\n    /// Private field.\n    #[serde(default)]\n    field: u8,\n}\n";
        assert_eq!(
            blanked(source)?,
            "\n#[derive(Debug, Clone, serde::Serialize)]\n#[serde(rename_all = \"snake_case\")]\nstruct Plain {\n\n    #[serde(default)]\n    field: u8,\n}\n"
        );
        Ok(())
    }

    #[test]
    fn source_that_does_not_parse_is_refused() {
        let refused = blank_unpublished_comments("// note\nfn broken( {\n");
        assert!(matches!(refused, Err(e) if e.contains("does not parse")));
    }

    #[test]
    fn a_conditional_attribute_is_judged_by_what_it_applies() -> Result<(), String> {
        let kept = "/// read by the conditional derive\n#[cfg_attr(feature = \"cli\", derive(Parser))]\nstruct A;\n";
        assert_eq!(blanked(kept)?, kept);
        let kept_macro =
            "/// read by the conditional macro\n#[cfg_attr(test, inline, describe)]\nfn b() {}\n";
        assert_eq!(blanked(kept_macro)?, kept_macro);
        let blind = "/// nothing reads this\n#[cfg_attr(test, must_use, derive(Debug, Clone))]\nstruct C;\n";
        assert_eq!(
            blanked(blind)?,
            "\n#[cfg_attr(test, must_use, derive(Debug, Clone))]\nstruct C;\n"
        );
        let nested =
            "/// read two levels down\n#[cfg_attr(a, cfg_attr(b, derive(Schema)))]\nstruct D;\n";
        assert_eq!(blanked(nested)?, nested);
        Ok(())
    }

    #[test]
    fn documentation_on_private_field_with_non_doc_blind_attribute_is_kept() -> Result<(), String> {
        let source = "struct Plain {\n    /// Macro reads this through cfg_attr.\n    #[cfg_attr(any(), describe)]\n    field: u8,\n}\n";
        assert_eq!(blanked(source)?, source);
        Ok(())
    }

    #[test]
    fn doc_comments_inside_attribute_macros_on_enclosing_impl_are_kept() -> Result<(), String> {
        let source = "#[tool_router]\nimpl Server {\n    /// The tool description the macro publishes.\n    #[cold]\n    fn lookup(&self) {}\n}\n";
        assert_eq!(blanked(source)?, source);
        Ok(())
    }

    #[test]
    fn doc_comments_inside_attribute_macros_on_enclosing_mod_trait_and_fn_are_kept()
    -> Result<(), String> {
        let mod_source = "#[route_mod]\nmod routes {\n    /// Endpoint help the macro reads.\n    fn index() {}\n}\n";
        assert_eq!(blanked(mod_source)?, mod_source);

        let trait_source =
            "#[describe_api]\ntrait Api {\n    /// Method schema text.\n    fn call(&self);\n}\n";
        assert_eq!(blanked(trait_source)?, trait_source);

        let nested_fn =
            "#[instrument]\nfn outer() {\n    /// Span field docs.\n    fn inner() {}\n}\n";
        assert_eq!(blanked(nested_fn)?, nested_fn);
        Ok(())
    }

    #[test]
    fn doc_blind_enclosing_items_still_blank_unpublished_documentation() -> Result<(), String> {
        let impl_source = "struct Server;\n\nimpl Server {\n    /// Internal helper note.\n    fn lookup(&self) {}\n}\n";
        assert_eq!(
            blanked(impl_source)?,
            "struct Server;\n\nimpl Server {\n\n    fn lookup(&self) {}\n}\n"
        );

        let mod_source =
            "#[cfg(unix)]\nmod inner {\n    /// Platform-only detail.\n    fn f() {}\n}\n";
        assert_eq!(
            blanked(mod_source)?,
            "#[cfg(unix)]\nmod inner {\n\n    fn f() {}\n}\n"
        );
        Ok(())
    }

    #[test]
    fn ripr_src_blanked_doc_comments_have_only_doc_blind_enclosing_attributes() -> Result<(), String>
    {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/ripr/src");
        let mut files = Vec::new();
        collect_rust_sources(&root, &mut files)?;
        files.sort();
        for path in files {
            let source = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
            let parsed = SourceFile::parse(&source, Edition::Edition2024);
            if let Some(error) = parsed.errors().first() {
                return Err(format!(
                    "{} does not parse, so its comments are not blanked: {error}",
                    path.display()
                ));
            }
            for comment in parsed
                .tree()
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter_map(ast::Comment::cast)
            {
                if comment.kind().doc.is_none() || !is_blanked(&comment) {
                    continue;
                }
                let Some(owner) = comment.syntax().parent() else {
                    return Err(format!(
                        "outer doc comment in {} has no owning syntax node",
                        path.display()
                    ));
                };
                if !macro_visibility_attributes_are_doc_blind(&owner) {
                    return Err(format!(
                        "would blank outer doc comment in {} while an enclosing item carries a non-doc-blind attribute",
                        path.display()
                    ));
                }
            }
            blank_unpublished_comments(&source)?;
        }
        Ok(())
    }

    fn collect_rust_sources(
        dir: &std::path::Path,
        out: &mut Vec<std::path::PathBuf>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                collect_rust_sources(&path, out)?;
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
        Ok(())
    }
}
