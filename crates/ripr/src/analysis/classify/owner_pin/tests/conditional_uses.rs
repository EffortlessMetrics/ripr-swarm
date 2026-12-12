//! A `use` under `#[cfg(..)]` or `#[cfg_attr(..)]` is recorded as
//! conditional. The parser gives those attributes their own meta kinds with
//! no path child, so reading the attribute's path alone recorded none.

use super::*;

fn conditional_paths(source: &str) -> Result<Vec<String>, String> {
    let parse = parse_clean_source_file(source).ok_or("the source must parse")?;
    let scopes = build_file_scopes(&parse.tree());
    let top = scopes
        .scopes
        .iter()
        .find(|scope| scope.stack.is_empty())
        .ok_or("the file scope must exist")?;
    Ok(top
        .conditional_uses
        .iter()
        .map(|import| import.path.clone())
        .collect())
}

#[test]
fn a_cfg_gated_use_is_conditional() -> Result<(), String> {
    for (source, expected) in [
        (
            "#[cfg(feature = \"a\")]\nuse kinds::Kind::*;\n",
            "kinds::Kind::*",
        ),
        ("#[cfg(not(test))]\nuse other::Thing;\n", "other::Thing"),
        (
            "#[cfg_attr(feature = \"a\", doc(hidden))]\nuse other::Thing;\n",
            "other::Thing",
        ),
    ] {
        assert_eq!(
            conditional_paths(source)?,
            vec![expected.to_string()],
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_plain_or_otherwise_attributed_use_is_not_conditional() -> Result<(), String> {
    for source in [
        "use kinds::Kind::*;\n",
        "#[doc(hidden)]\nuse other::Thing;\n",
        "/// Docs.\npub use other::Thing;\n",
    ] {
        assert_eq!(conditional_paths(source)?, Vec::<String>::new(), "{source}");
    }
    Ok(())
}
