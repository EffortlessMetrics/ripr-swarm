#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::super::build_index;
use super::{DocExample, doc_examples};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Creates an exclusively owned fixture directory (#17292).
///
/// Several tests reach this helper with the same `name`, and nextest runs
/// them as concurrent processes. A wall-clock stamp is not unique across
/// processes (hosted runner clocks can tick coarser than a nanosecond), and
/// `create_dir_all` would silently share a colliding directory, letting one
/// test overwrite another's `Cargo.toml` or remove it on drop. `tempfile`
/// picks a random suffix and creates the directory exclusively, retrying on
/// collision.
fn temp_dir(name: &str) -> Result<TempDir, Box<dyn Error>> {
    // `.cargo/config.toml` points the temp parent at the checkout's `target/`,
    // which may not exist yet.
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent)?;
    let root = tempfile::Builder::new()
        .prefix(&format!("ripr-{name}-"))
        .tempdir_in(&parent)?
        .keep();
    Ok(TempDir(root))
}

const WIRE: &str = "/// Reads a big-endian `u16`.
///
/// ```
/// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);
/// ```
pub fn read_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
";

fn examples(source: &str) -> Vec<(usize, Vec<String>, usize)> {
    doc_examples(source, None)
        .into_iter()
        .map(
            |DocExample {
                 fence_line,
                 code,
                 item_line,
             }| (fence_line, code, item_line),
        )
        .collect()
}

#[test]
fn a_plain_fence_on_a_function_is_one_example_at_its_lines() {
    assert_eq!(
        examples(WIRE),
        vec![(
            3,
            vec!["assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);".to_string()],
            6
        )]
    );
}

#[test]
fn only_plain_rust_and_edition_fences_run() {
    for (info, runs) in [
        ("", true),
        ("rust", true),
        ("rust,edition2021", true),
        ("rust edition2021", true),
        ("edition2021 ignore", false),
        ("edition2024", true),
        ("ignore", false),
        ("rust,ignore", false),
        ("no_run", false),
        ("compile_fail", false),
        ("should_panic", false),
        ("text", false),
        ("toml", false),
    ] {
        let source = WIRE.replace("/// ```\n/// assert", &format!("/// ```{info}\n/// assert"));
        assert_eq!(!examples(&source).is_empty(), runs, "fence `{info}`");
    }
}

#[test]
fn hidden_lines_are_restored_and_a_main_refuses() {
    let hidden = "/// ```\n/// # use wire::read_u16;\n/// #\n/// ## not hidden\n/// assert_eq!(read_u16(&[0, 1]), 1);\n/// ```\npub fn read_u16() {}\n";
    assert_eq!(
        examples(hidden),
        vec![(
            1,
            vec![
                "use wire::read_u16;".to_string(),
                String::new(),
                "# not hidden".to_string(),
                "assert_eq!(read_u16(&[0, 1]), 1);".to_string(),
            ],
            7
        )]
    );
    let main = "/// ```\n/// fn main() {\n///     assert_eq!(wire::f(), 1);\n/// }\n/// ```\npub fn f() -> u8 { 1 }\n";
    assert!(examples(main).is_empty());
}

#[test]
fn an_unclosed_fence_inner_docs_and_plain_comments_yield_nothing() {
    for source in [
        "/// ```\n/// assert_eq!(wire::f(), 1);\npub fn f() -> u8 { 1 }\n",
        "//! ```\n//! assert_eq!(wire::f(), 1);\n//! ```\npub fn f() -> u8 { 1 }\n",
        "//// ```\n//// assert_eq!(wire::f(), 1);\n//// ```\npub fn f() -> u8 { 1 }\n",
        "// ```\n// assert_eq!(wire::f(), 1);\n// ```\npub fn f() -> u8 { 1 }\n",
    ] {
        assert!(examples(source).is_empty(), "{source}");
    }
}

#[test]
fn backticks_markdown_may_not_read_as_a_code_block_yield_nothing() {
    // An HTML comment (a commented-out example), a `~~~` fence around the
    // backticks, or an indented code block: rustdoc runs none of them.
    let example = "/// ```\n/// assert_eq!(wire::f(), 1);\n/// ```\n";
    let item = "pub fn f() -> u8 { 1 }\n";
    assert_eq!(examples(&format!("{example}{item}")).len(), 1);
    for wrapped in [
        format!("/// <!--\n{example}/// -->\n{item}"),
        format!("/// ~~~text\n{example}/// ~~~\n{item}"),
        format!(
            "/// Text.\n///\n///     ```\n///     assert_eq!(wire::f(), 1);\n///     ```\n{item}"
        ),
        format!("/// Text.\n///\n///\t```\n///\tassert_eq!(wire::f(), 1);\n///\t```\n{item}"),
    ] {
        assert!(examples(&wrapped).is_empty(), "{wrapped}");
    }
}

#[test]
fn the_synthetic_source_keeps_the_comment_lines() {
    let example = &doc_examples(WIRE, None)[0];
    let source = example.synthetic_source();
    let lines: Vec<&str> = source.lines().collect();
    assert_eq!(lines[2], "#[test] fn ripr_doctest() {");
    assert_eq!(
        lines[3],
        "assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);"
    );
    assert_eq!(lines[4], "}");
}

fn package(root: &Path, manifest_extra: &str, lib: &str) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"wire\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{manifest_extra}"
        ),
    )?;
    fs::write(root.join("src/lib.rs"), lib)?;
    Ok(())
}

/// (name, start line, calls `read_u16`) of each registered doc example.
type Doctests = Vec<(String, usize, bool)>;

fn doctests(root: &Path, files: &[&str]) -> Result<Doctests, Box<dyn Error>> {
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let index = build_index(root, &files)?;
    Ok(index
        .tests()
        .iter()
        .filter(|test| index.doctest_source(test).is_some())
        .map(|test| {
            (
                test.name.clone(),
                test.start_line,
                test.calls.iter().any(|call| call.name == "read_u16"),
            )
        })
        .collect())
}

#[test]
fn a_library_doc_example_is_indexed_as_a_test() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("doctest-indexed")?;
    package(&dir.0, "", WIRE)?;
    let index = build_index(&dir.0, &[PathBuf::from("src/lib.rs")])?;
    let test = index
        .tests()
        .iter()
        .find(|test| index.doctest_source(test).is_some())
        .cloned()
        .ok_or("doc example not indexed")?;
    assert_eq!(test.name, "src/lib.rs - read_u16 (line 3)");
    assert_eq!((test.start_line, test.end_line), (3, 5));
    assert!(
        test.calls
            .iter()
            .any(|call| call.name == "read_u16" && call.line == 4)
    );
    assert_eq!(test.assertions.len(), 1);
    assert_eq!(test.assertions[0].line, 4);
    Ok(())
}

#[test]
fn a_module_of_the_library_runs_its_doc_examples() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("doctest-module")?;
    package(&dir.0, "", "pub mod codec;\n")?;
    fs::write(dir.0.join("src/codec.rs"), WIRE)?;
    assert_eq!(
        doctests(&dir.0, &["src/lib.rs", "src/codec.rs"])?,
        vec![("src/codec.rs - read_u16 (line 3)".to_string(), 3, true)]
    );
    Ok(())
}

#[test]
fn targets_rustdoc_does_not_test_register_nothing() -> Result<(), Box<dyn Error>> {
    // Control and refusals side by side: the same comment counts only in a
    // default library that keeps doctests on.
    for (manifest, lib_file, expected) in [
        ("", "src/lib.rs", 1),
        ("[lib]\ndoctest = false\n", "src/lib.rs", 0),
        ("[lib]\ncrate-type = [\"cdylib\"]\n", "src/lib.rs", 0),
        ("[lib]\npath = \"src/other.rs\"\n", "src/lib.rs", 0),
        ("[package.metadata]\nx = 1\n", "src/main.rs", 0),
        (
            "[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n",
            "src/lib.rs",
            1,
        ),
        ("[lib]\ncrate-type = [\"rlib\"]\n", "src/lib.rs", 1),
        ("[lib]\nproc-macro = true\n", "src/lib.rs", 0),
        ("[lib]\ncrate-type = [\"proc-macro\"]\n", "src/lib.rs", 0),
        ("[lib]\ndoctest = \"yes\"\n", "src/lib.rs", 0),
        ("[lib]\ncrate_type = [\"staticlib\"]\n", "src/lib.rs", 0),
        ("[lib]\ncrate_type = [\"rlib\"]\n", "src/lib.rs", 1),
        ("[lib]\nproc_macro = true\n", "src/lib.rs", 0),
        ("autolib = false\n", "src/lib.rs", 0),
        ("autolib = false\n[lib]\nname = \"wire\"\n", "src/lib.rs", 1),
        ("autolib = \"no\"\n", "src/lib.rs", 0),
        // A manifest that spells its targets out, as `cargo package` writes
        // it, keeps the library's doc examples (#22103).
        (
            "autolib = false\nautobins = false\n[lib]\npath = \"src/lib.rs\"\n",
            "src/lib.rs",
            1,
        ),
        (
            "[[test]]\nname = \"all\"\npath = \"tests/lib.rs\"\n",
            "src/lib.rs",
            1,
        ),
        (
            "[[bench]]\nname = \"b\"\npath = \"perf/b.rs\"\n[[bin]]\nname = \"t\"\npath = \"tool/t.rs\"\n",
            "src/lib.rs",
            1,
        ),
        (
            "autolib = false\n[lib]\npath = \"src/other.rs\"\n[[test]]\nname = \"all\"\npath = \"tests/lib.rs\"\n",
            "src/lib.rs",
            0,
        ),
    ] {
        let dir = temp_dir("doctest-targets")?;
        package(&dir.0, manifest, "")?;
        fs::write(dir.0.join(lib_file), WIRE)?;
        assert_eq!(
            doctests(&dir.0, &[lib_file])?.len(),
            expected,
            "{manifest} {lib_file}"
        );
    }
    Ok(())
}

#[test]
fn a_file_reached_other_than_by_a_plain_mod_registers_nothing() -> Result<(), Box<dyn Error>> {
    // The same module file counts only when a plain `mod` composes it into
    // the library: not under `#[cfg(test)]`, through `include!`, or when
    // the library leaves it unresolved.
    for (lib, expected) in [
        ("mod wire_mod;\n", 1),
        ("#[cfg(test)]\nmod wire_mod;\n", 0),
        ("include!(\"wire_mod.rs\");\n", 0),
        ("", 0),
    ] {
        let dir = temp_dir("doctest-compose")?;
        package(&dir.0, "", lib)?;
        fs::write(dir.0.join("src/wire_mod.rs"), WIRE)?;
        assert_eq!(
            doctests(&dir.0, &["src/lib.rs", "src/wire_mod.rs"])?.len(),
            expected,
            "{lib}"
        );
    }
    Ok(())
}

#[test]
fn html_blocks_and_split_doc_fragments_yield_nothing() {
    let example = "/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\n";
    for source in [
        // A collapsible example: the backticks are raw HTML in the block.
        format!(
            "/// <details><summary>Example</summary>\n///\n{example}/// </details>\npub fn read_u16() {{}}\n"
        ),
        format!("/// </div>\n{example}pub fn read_u16() {{}}\n"),
        // rustdoc joins fragments, so the fence may open in another one.
        format!("/// ```text\n#[doc = \"x\"]\n{example}pub fn read_u16() {{}}\n"),
        format!("{example}#[cfg_attr(docsrs, doc = \"x\")]\npub fn read_u16() {{}}\n"),
        format!("/// ```text\n#[inline]\n{example}pub fn read_u16() {{}}\n"),
        format!("{example}// note\n/// more\npub fn read_u16() {{}}\n"),
        // A tag whose attribute holds a URL is still a tag.
        format!("/// <img src=\"https://example.com/a.png\">\n{example}pub fn read_u16() {{}}\n"),
    ] {
        assert_eq!(examples(&source), Vec::new(), "{source}");
    }
    // Controls: an autolink is not a tag, and a whole-line attribute
    // between the comment and the function is skipped.
    for source in [
        format!("/// See <https://example.com>.\n{example}pub fn read_u16() {{}}\n"),
        format!("{example}#[inline]\n#[must_use]\npub fn read_u16() {{}}\n"),
    ] {
        assert_eq!(examples(&source).len(), 1, "{source}");
    }
}

#[test]
fn a_one_line_attributed_item_keeps_its_own_comment() -> Result<(), Box<dyn Error>> {
    // The comment documents `helper`, compiled out under `cfg(test)`; it
    // does not pass to the next function.
    let example = "/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\n";
    let dir = temp_dir("doctest-one-line-attr")?;
    for (lib, expected) in [
        (
            format!("{example}#[cfg(test)] pub fn helper() {{}}\npub fn read_u16() {{}}\n"),
            0,
        ),
        (format!("{example}#[inline] pub fn read_u16() {{}}\n"), 0),
        (format!("{example}#[inline]\npub fn read_u16() {{}}\n"), 1),
        (
            format!("{example}#[inline] // hot\npub fn read_u16() {{}}\n"),
            1,
        ),
        // An attribute that does not close on its line is the item line.
        (
            format!(
                "{example}#[deprecated(note = \"[\")] pub(crate) fn helper() {{}}\npub fn read_u16() {{}}\n"
            ),
            0,
        ),
    ] {
        package(&dir.0, "", &lib)?;
        assert_eq!(doctests(&dir.0, &["src/lib.rs"])?.len(), expected, "{lib}");
    }
    Ok(())
}

#[test]
fn fences_need_matching_ticks_and_items_need_fn_qualifiers_only() -> Result<(), Box<dyn Error>> {
    // A four-backtick fence closes only at four or more backticks, so the
    // inner three-backtick line is code, not a close.
    let four = "/// ````\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\n/// ````\npub fn read_u16() {}\n";
    assert_eq!(examples(four).len(), 1);
    assert_eq!(
        examples(four).first().map(|example| example.1.clone()),
        Some(vec![
            "assert_eq!(wire::read_u16(&[0, 1]), 1);".to_string(),
            "```".to_string()
        ])
    );
    // Only `pub` and fn qualifiers may precede `fn` on the item line.
    let dir = temp_dir("doctest-qualifiers")?;
    for (head, expected) in [
        ("pub const fn read_u16", 1),
        ("pub async unsafe fn read_u16", 1),
        ("pub extern \"C\" fn read_u16", 1),
        ("pub default fn read_u16", 0),
    ] {
        let lib = WIRE.replace("pub fn read_u16", head);
        package(&dir.0, "", &lib)?;
        assert_eq!(doctests(&dir.0, &["src/lib.rs"])?.len(), expected, "{head}");
    }
    Ok(())
}

#[test]
fn doc_examples_in_test_code_or_on_non_functions_register_nothing() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("doctest-test-code")?;
    let lib = format!(
        "#[cfg(test)]\nmod tests {{\n{}\n}}\n\n/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\npub struct Frame;\n",
        WIRE
    );
    package(&dir.0, "", &lib)?;
    assert_eq!(doctests(&dir.0, &["src/lib.rs"])?, Vec::new());
    // A comment on a statement whose trailing comment mentions the owner,
    // and examples on functions callers outside the crate cannot reach.
    for lib in [
        "pub fn read_u16(bytes: &[u8]) -> u16 {\n    /// ```\n    /// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);\n    /// ```\n    let _x = 1; // fn read_u16\n    u16::from_be_bytes([bytes[0], bytes[1]])\n}\n".to_string(),
        // A nested item's comment, whose trailing comment or tail mentions
        // `fn read_u16`, is not the function's either.
        "pub fn read_u16(bytes: &[u8]) -> u16 {\n    /// ```\n    /// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);\n    /// ```\n    pub struct Inner; // fn read_u16\n    u16::from_be_bytes([bytes[0], bytes[1]])\n}\n".to_string(),
        "pub fn read_u16(bytes: &[u8]) -> u16 {\n    /// ```\n    /// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);\n    /// ```\n    pub static X: u8 = { fn read_u16() {} 0 };\n    u16::from_be_bytes([bytes[0], bytes[1]])\n}\n".to_string(),
        WIRE.replace("pub fn read_u16", "fn read_u16"),
        WIRE.replace("pub fn read_u16", "pub(crate) fn read_u16"),
    ] {
        package(&dir.0, "", &lib)?;
        assert_eq!(doctests(&dir.0, &["src/lib.rs"])?, Vec::new(), "{lib}");
    }
    // Control: the same function outside the test module registers its
    // example, so the refusal above is the module's, not the comment's.
    let control = format!("{WIRE}\n#[cfg(test)]\nmod tests {{}}\n");
    package(&dir.0, "", &control)?;
    assert_eq!(
        doctests(&dir.0, &["src/lib.rs"])?,
        vec![("src/lib.rs - read_u16 (line 3)".to_string(), 3, true)]
    );
    Ok(())
}

#[test]
fn cfg_gated_items_and_inner_cfg_files_register_nothing() -> Result<(), Box<dyn Error>> {
    let example = "/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\n";
    let dir = temp_dir("doctest-cfg-gated")?;
    for lib in [
        format!("{example}#[cfg(feature = \"x\")]\npub fn read_u16() {{}}\n"),
        format!("{example}#[cfg(not(doctest))]\npub fn read_u16() {{}}\n"),
        format!("{example}#[cfg_attr(docsrs, doc = \"x\")]\npub fn read_u16() {{}}\n"),
    ] {
        package(&dir.0, "", &lib)?;
        assert_eq!(doctests(&dir.0, &["src/lib.rs"])?, Vec::new(), "{lib}");
        assert_eq!(examples(&lib), Vec::new(), "{lib}");
    }
    package(&dir.0, "", &format!("#![cfg(feature = \"x\")]\n{WIRE}"))?;
    assert_eq!(doctests(&dir.0, &["src/lib.rs"])?, Vec::new());
    // An inner `#![cfg_attr(.., cfg(..))]` can add a gate, so it refuses too.
    package(
        &dir.0,
        "",
        &format!("#![cfg_attr(feature = \"x\", cfg(any()))]\n{WIRE}"),
    )?;
    assert_eq!(doctests(&dir.0, &["src/lib.rs"])?, Vec::new());
    // An inner `#![cfg_attr(..)]` is an ordinary crate-root header, not a gate.
    package(
        &dir.0,
        "",
        &format!("#![cfg_attr(docsrs, feature(doc_cfg))]\n{WIRE}"),
    )?;
    assert_eq!(doctests(&dir.0, &["src/lib.rs"])?.len(), 1);
    let cfg_doctest = format!("{example}#[cfg(doctest)]\npub fn read_u16() {{}}\n");
    assert_eq!(examples(&cfg_doctest).len(), 1);
    // And it registers through the index, not just the example scan.
    package(&dir.0, "", &cfg_doctest)?;
    assert_eq!(doctests(&dir.0, &["src/lib.rs"])?.len(), 1);
    Ok(())
}

#[test]
fn a_spaced_doc_attribute_before_the_run_is_a_shared_document() {
    // rustdoc joins `#[ doc = ".."]` with the `///` run below it, so the
    // opening fence in the attribute closes at the run's first fence.
    let lib = "#[ doc = \"```text\"]\n/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\npub fn read_u16() {}\n";
    assert_eq!(examples(lib), Vec::new(), "{lib}");
}

#[test]
fn cfg_doctest_attribute_is_allowed_between_doc_and_item() {
    use super::doc_examples;
    assert!(super::attribute_is_cfg_doctest("#[cfg(doctest)]"));
    assert!(!super::between_doc_and_item_cfg_refuses(
        "#[cfg(doctest)]",
        None
    ));
    assert!(super::between_doc_and_item_cfg_refuses(
        "#[cfg(feature = \"x\")]",
        None
    ));
    let example = "/// ```\n/// assert_eq!(1, 1);\n/// ```\n";
    let lib = format!("{example}#[cfg(doctest)]\npub fn read_u16() {{}}\n");
    assert_eq!(doc_examples(&lib, None).len(), 1, "{lib}");
}

#[test]
fn a_doctest_source_answers_only_for_the_registered_test() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("doctest-identity")?;
    package(&dir.0, "", WIRE)?;
    let index = build_index(&dir.0, &[PathBuf::from("src/lib.rs")])?;
    let test = index
        .tests()
        .iter()
        .find(|test| index.doctest_source(test).is_some())
        .cloned()
        .ok_or("doc example not indexed")?;
    let expected = doc_examples(WIRE, None)
        .first()
        .map(DocExample::synthetic_source);
    assert_eq!(index.doctest_source(&test), expected.as_deref());
    // Another test at the same coordinates does not borrow the source.
    let mut other = test;
    other.name = "read_u16_works".to_string();
    assert_eq!(index.doctest_source(&other), None);
    Ok(())
}

const GATED_EXAMPLE: &str = "/// ```\n/// assert_eq!(wire::read_u16(&[0, 1]), 1);\n/// ```\n";

/// How many doc examples register for `lib` in a package whose manifest has
/// `manifest_extra` appended (RIPR-SPEC-0279, default-feature gates, #12230).
fn registered_with_manifest(manifest_extra: &str, lib: &str) -> Result<usize, Box<dyn Error>> {
    let dir = temp_dir("doctest-default-features")?;
    package(&dir.0, manifest_extra, lib)?;
    Ok(doctests(&dir.0, &["src/lib.rs"])?.len())
}

fn gated_item(gate: &str) -> String {
    format!("{GATED_EXAMPLE}{gate}\npub fn read_u16() {{}}\n")
}

#[test]
fn a_default_feature_gate_registers_the_example() -> Result<(), Box<dyn Error>> {
    let features = "\n[features]\ndefault = [\"std\"]\nstd = [\"alloc\"]\nalloc = []\nextra = []\n";
    for gate in [
        "#[cfg(feature = \"std\")]",
        // Reached through another default feature.
        "#[cfg(feature = \"alloc\")]",
        "#[cfg(feature=\"alloc\")]",
        "#[cfg(all(feature = \"std\", feature = \"alloc\"))]",
        "#[cfg(any(feature = \"extra\", feature = \"alloc\"))]",
        "#[cfg(all(doctest, feature = \"alloc\"))]",
        // Two stacked gates are a conjunction; both hold.
        "#[cfg(feature = \"std\")]\n#[cfg(feature = \"alloc\")]",
    ] {
        assert_eq!(
            registered_with_manifest(features, &gated_item(gate))?,
            1,
            "{gate}"
        );
    }
    // The shape in rust-hex: a default feature that is a bare optional name.
    assert_eq!(
        registered_with_manifest(
            "\n[features]\ndefault = [\"std\"]\nstd = [\"alloc\"]\nalloc = []\n",
            &gated_item("#[must_use]\n#[cfg(feature = \"alloc\")]"),
        )?,
        1
    );
    // An inner gate that holds is no gate at all.
    assert_eq!(
        registered_with_manifest(features, &format!("#![cfg(feature = \"std\")]\n{WIRE}"))?,
        1
    );
    Ok(())
}

#[test]
fn a_gate_that_may_be_off_in_a_plain_cargo_test_still_refuses() -> Result<(), Box<dyn Error>> {
    let features =
        "\n[features]\ndefault = [\"std\"]\nstd = []\nextra = []\nserde = [\"dep:serde\"]\n";
    for gate in [
        // Declared but not default.
        "#[cfg(feature = \"extra\")]",
        // Not declared at all.
        "#[cfg(feature = \"nope\")]",
        // One false conjunct; `all()` has no operand to prove anything.
        "#[cfg(all(feature = \"std\", feature = \"extra\"))]",
        "#[cfg(all())]",
        "#[cfg(any())]",
        // Negations are never resolved, whichever way the default points.
        "#[cfg(not(feature = \"extra\"))]",
        "#[cfg(not(feature = \"std\"))]",
        "#[cfg(not(not(feature = \"std\")))]",
        "#[cfg(any(not(feature = \"extra\"), feature = \"extra\"))]",
        // Other predicates: target, custom cfg, test, a feature next to one.
        "#[cfg(target_os = \"linux\")]",
        "#[cfg(unix)]",
        "#[cfg(my_flag)]",
        "#[cfg(all(feature = \"std\", target_os = \"linux\"))]",
        "#[cfg(test)]",
        "#[cfg(not(doctest))]",
        // A stacked pair is a conjunction: one false gate refuses.
        "#[cfg(feature = \"std\")]\n#[cfg(feature = \"extra\")]",
        // `cfg_attr` never resolves, even around a default feature.
        "#[cfg_attr(feature = \"std\", inline)]",
        // A dependency's feature is not this package's feature.
        "#[cfg(feature = \"serde\")]",
        // Malformed predicates read as not true.
        "#[cfg(feature)]",
        "#[cfg(feature = std)]",
        "#[cfg(feature = \"\")]",
        "#[cfg(all(feature = \"std\",,feature = \"std\"))]",
        "#[cfg(all(feature = \"std\"]",
        "#[cfg(feature = \"std\" \"x\")]",
    ] {
        assert_eq!(
            registered_with_manifest(features, &gated_item(gate))?,
            0,
            "{gate}"
        );
    }
    // An inner gate that is not provably true still gates the file.
    for inner in [
        "#![cfg(feature = \"extra\")]",
        "#![cfg(not(feature = \"std\"))]",
        "#![cfg_attr(feature = \"std\", cfg(feature = \"std\"))]",
    ] {
        assert_eq!(
            registered_with_manifest(features, &format!("{inner}\n{WIRE}"))?,
            0,
            "{inner}"
        );
    }
    Ok(())
}

#[test]
fn only_the_manifest_default_closure_counts_as_enabled() -> Result<(), Box<dyn Error>> {
    let gate = gated_item("#[cfg(feature = \"std\")]");
    // No `[features]` table, or none that names the feature.
    assert_eq!(registered_with_manifest("", &gate)?, 0);
    assert_eq!(
        registered_with_manifest("\n[features]\nstd = []\n", &gate)?,
        0,
        "declared, but there is no `default` list"
    );
    assert_eq!(
        registered_with_manifest("\n[features]\ndefault = []\nstd = []\n", &gate)?,
        0
    );
    // `dep:`, `name/feature` and `name?/feature` entries add no feature of
    // this package (the dependency forms are covered below).
    for default in ["\"dep:std\"", "\"std/extra\"", "\"std?/extra\""] {
        assert_eq!(
            registered_with_manifest(
                &format!("\n[features]\ndefault = [{default}]\nstd = []\n"),
                &gate
            )?,
            0,
            "{default}"
        );
    }
    // A value the reader cannot follow resolves nothing.
    for manifest in [
        "\n[features]\ndefault = \"std\"\nstd = []\n",
        "\n[features]\ndefault = [1]\nstd = []\n",
        "\n[features]\ndefault = [\"mid\"]\nmid = \"std\"\nstd = []\n",
    ] {
        assert_eq!(registered_with_manifest(manifest, &gate)?, 0, "{manifest}");
    }
    // An undeclared default entry is credited only as an optional
    // dependency's implicit feature (review bot, #12368); `dep:` removes it.
    let gate_serde = gated_item("#[cfg(feature = \"serde\")]");
    for (manifest, expected) in [
        (
            "\n[features]\ndefault = [\"serde\"]\n\n[dependencies]\nserde = { version = \"1\", optional = true }\n",
            1,
        ),
        (
            "\n[features]\ndefault = [\"serde\"]\n\n[target.'cfg(unix)'.dependencies]\nserde = { version = \"1\", optional = true }\n",
            1,
        ),
        // Not optional, not a dependency at all: Cargo would reject this.
        (
            "\n[features]\ndefault = [\"serde\"]\n\n[dependencies]\nserde = \"1\"\n",
            0,
        ),
        ("\n[features]\ndefault = [\"serde\"]\n", 0),
        // `dep:serde` anywhere switches the implicit feature off.
        (
            "\n[features]\ndefault = [\"serde\"]\njson = [\"dep:serde\"]\n\n[dependencies]\nserde = { version = \"1\", optional = true }\n",
            0,
        ),
        // A dev-dependency never makes an implicit feature.
        (
            "\n[features]\ndefault = [\"serde\"]\n\n[dev-dependencies]\nserde = { version = \"1\", optional = true }\n",
            0,
        ),
    ] {
        assert_eq!(
            registered_with_manifest(manifest, &gate_serde)?,
            expected,
            "{manifest}"
        );
    }
    // A plain `name/feature` entry enables the optional dependency `name`
    // and so its implicit feature; the weak form and `dep:` do not
    // (review bot, #12368).
    for (default, expected) in [
        ("\"serde/std\"", 1),
        ("\"serde?/std\"", 0),
        ("\"dep:serde\"", 0),
    ] {
        assert_eq!(
            registered_with_manifest(
                &format!(
                    "\n[features]\ndefault = [{default}]\n\n[dependencies]\nserde = {{ version = \"1\", optional = true }}\n"
                ),
                &gate_serde
            )?,
            expected,
            "{default}"
        );
    }
    // `dep:serde` elsewhere turns the implicit feature off, so `serde/std`
    // no longer makes `feature = "serde"` true.
    assert_eq!(
        registered_with_manifest(
            "\n[features]\ndefault = [\"serde/std\"]\njson = [\"dep:serde\"]\n\n[dependencies]\nserde = { version = \"1\", optional = true }\n",
            &gate_serde
        )?,
        0
    );
    // A declared `default` feature is enabled; an undeclared one is not.
    let gate_default = gated_item("#[cfg(feature = \"default\")]");
    assert_eq!(
        registered_with_manifest("\n[features]\ndefault = []\n", &gate_default)?,
        1
    );
    assert_eq!(
        registered_with_manifest("\n[features]\nstd = []\n", &gate_default)?,
        0
    );
    // `default` named in its own list, directly or through a cycle, must
    // terminate (review of da949b6ea). Entries beside the cycle still resolve.
    for manifest in [
        "\n[features]\ndefault = [\"default\"]\nstd = []\n",
        "\n[features]\ndefault = [\"default\", \"std\"]\nstd = []\n",
        "\n[features]\ndefault = [\"a\"]\na = [\"default\", \"std\"]\nstd = []\n",
        "\n[features]\ndefault = [\"a\"]\na = [\"a\", \"std\"]\nstd = []\n",
    ] {
        let expected = usize::from(manifest.contains("\"std\"]") || manifest.contains(", \"std\""));
        assert_eq!(
            registered_with_manifest(manifest, &gate)?,
            expected,
            "{manifest}"
        );
    }
    // A cyclic feature list terminates and still resolves what it reaches.
    assert_eq!(
        registered_with_manifest(
            "\n[features]\ndefault = [\"a\"]\na = [\"b\"]\nb = [\"a\", \"std\"]\nstd = []\n",
            &gate
        )?,
        1
    );
    Ok(())
}

#[test]
fn gate_resolution_answers_only_provably_true() {
    use super::gate_is_provably_true;
    use std::collections::BTreeSet;
    let defaults: BTreeSet<String> = ["a", "b"].iter().map(|name| name.to_string()).collect();
    for (predicate, expected) in [
        ("feature = \"a\"", true),
        ("feature=\"a\"", true),
        (" feature = \"b\" ", true),
        ("doctest", true),
        ("all(feature = \"a\", feature = \"b\")", true),
        ("all(feature = \"a\", feature = \"b\",)", true),
        ("any(feature = \"c\", feature = \"a\")", true),
        ("all(any(feature = \"c\", feature = \"a\"), doctest)", true),
        ("feature = \"c\"", false),
        ("feature = \"\"", false),
        ("feature = a", false),
        ("Feature = \"a\"", false),
        ("all()", false),
        ("any()", false),
        ("not(feature = \"c\")", false),
        ("all(feature = \"a\", not(feature = \"c\"))", false),
        ("all(feature = \"a\", feature = \"c\")", false),
        ("target_os = \"linux\"", false),
        ("test", false),
        ("all(feature = \"a\"", false),
        ("all(feature = \"a\"))", false),
        ("all(feature = \"a\" feature = \"b\")", false),
        ("all(,feature = \"a\")", false),
        ("any(feature = \"a\", ,)", false),
        ("feature = \"a\\\"\"", false),
        ("", false),
    ] {
        assert_eq!(
            gate_is_provably_true(predicate, &defaults),
            expected,
            "{predicate}"
        );
    }
}

#[test]
fn a_test_gate_resolves_with_test_as_the_build_flag() {
    use super::test_gate_is_default_enabled;
    use std::collections::BTreeSet;
    let defaults: BTreeSet<String> = ["a"].iter().map(|name| name.to_string()).collect();
    for (attribute, expected) in [
        ("#[cfg(feature = \"a\")]", true),
        ("#![cfg(feature = \"a\")]", true),
        ("  #[cfg(all(test, feature = \"a\"))]\n", true),
        ("#[cfg(any(feature = \"c\", feature = \"a\"))]", true),
        // `doctest` is the doc-example build's flag, not a test target's.
        ("#[cfg(all(doctest, feature = \"a\"))]", false),
        ("#[cfg(feature = \"c\")]", false),
        ("#[cfg(not(feature = \"c\"))]", false),
        ("#[cfg(all(feature = \"a\", unix))]", false),
        ("#[cfg_attr(feature = \"a\", ignore)]", false),
        ("#[ignore]", false),
        ("#[cfg(feature = \"a\"", false),
    ] {
        assert_eq!(
            test_gate_is_default_enabled(attribute, Some(&defaults)),
            expected,
            "{attribute}"
        );
        // Without the native-host marker no target negation resolves.
        assert!(
            !test_gate_is_default_enabled("#[cfg(not(target_family = \"wasm\"))]", Some(&defaults)),
            "{attribute}"
        );
        assert!(
            !test_gate_is_default_enabled(attribute, None),
            "no manifest authority: {attribute}"
        );
    }
}

#[test]
fn cargo_target_cfg_does_not_treat_bare_linux_as_target_os() {
    use super::cargo_target_cfg_predicate_is_active;
    use std::collections::BTreeSet;
    let defaults = BTreeSet::new();
    assert!(
        !cargo_target_cfg_predicate_is_active("unix", &defaults, false),
        "host cfg atoms are inactive when the workspace may select another target"
    );
    assert!(
        !cargo_target_cfg_predicate_is_active("test", &defaults, true),
        "`test` is not in rustc cfg for target dependency tables"
    );
    assert!(
        !cargo_target_cfg_predicate_is_active("feature = \"on\"", &defaults, true),
        "`feature` predicates are invalid in target dependency tables"
    );
    if cfg!(target_os = "linux") {
        assert!(
            !cargo_target_cfg_predicate_is_active("linux", &defaults, true),
            "bare `linux` is not a rustc cfg option"
        );
        assert!(
            !cargo_target_cfg_predicate_is_active("not(linux)", &defaults, true),
            "`not(linux)` is unsettled without a `linux` atom"
        );
        assert!(cargo_target_cfg_predicate_is_active(
            "target_os = \"linux\"",
            &defaults,
            true,
        ));
        for predicate in [
            "any(linux, target_os = \"linux\")",
            "any(target_os = \"linux\", linux)",
        ] {
            assert!(
                cargo_target_cfg_predicate_is_active(predicate, &defaults, true),
                "operand order must not hide a decisive `any` arm: {predicate}"
            );
        }
        for predicate in [
            "all(target_os = \"windows\", linux)",
            "all(linux, target_os = \"windows\")",
        ] {
            assert!(
                !cargo_target_cfg_predicate_is_active(predicate, &defaults, true),
                "operand order must not hide a decisive `all` arm: {predicate}"
            );
        }
    }
}

#[test]
fn a_test_gate_negating_a_non_host_target_resolves_on_a_native_host_build() {
    use super::{NATIVE_HOST_TEST_BUILD, test_gate_is_default_enabled};
    use std::collections::BTreeSet;
    let native: BTreeSet<String> = ["a", NATIVE_HOST_TEST_BUILD]
        .iter()
        .map(|name| name.to_string())
        .collect();
    let configured: BTreeSet<String> = ["a"].iter().map(|name| name.to_string()).collect();
    for (attribute, expected) in [
        // #20686: a `cfg_attr` under a WebAssembly target applies nothing.
        (
            "#[cfg_attr(target_family = \"wasm\", wasm_bindgen_test)]",
            true,
        ),
        (
            "#[cfg_attr(all(target_arch = \"wasm32\", feature = \"js\"), ignore, wasm_bindgen_test)]",
            true,
        ),
        // On the host this function is no test.
        ("#[cfg_attr(target_family = \"wasm\", test)]", false),
        ("#[cfg_attr(target_family = \"wasm\", tokio::test)]", false),
        ("#![cfg_attr(target_family = \"wasm\", no_std)]", false),
        ("#[cfg_attr(unix, ignore)]", false),
        ("#[cfg_attr(feature = \"js\", wasm_bindgen_test)]", false),
        (
            "#[cfg_attr(any(target_family = \"wasm\", unix), ignore)]",
            false,
        ),
        ("#[cfg(not(target_family = \"wasm\"))]", true),
        ("#[cfg(not(target_arch = \"wasm32\"))]", true),
        ("#[cfg(not(target_arch = \"wasm64\"))]", true),
        (
            "#![cfg(not(any(target_arch = \"wasm32\", target_arch = \"wasm64\")))]",
            true,
        ),
        (
            "#[cfg(not(all(target_arch = \"wasm32\", target_os = \"unknown\")))]",
            true,
        ),
        (
            "#[cfg(all(test, feature = \"a\", not(target_family = \"wasm\")))]",
            true,
        ),
        // Only predicates false on every native host are negated.
        ("#[cfg(target_family = \"wasm\")]", false),
        ("#[cfg(not(unix))]", false),
        ("#[cfg(not(windows))]", false),
        ("#[cfg(not(target_os = \"linux\"))]", false),
        ("#[cfg(not(target_family = \"unix\"))]", false),
        ("#[cfg(not(any(target_arch = \"wasm32\", unix)))]", false),
        ("#[cfg(not(target_family = \"wasm\", unix))]", false),
        ("#[cfg(not(not(target_family = \"wasm\")))]", false),
        ("#[cfg(not(feature = \"absent\"))]", false),
        ("#[cfg(not(target_family = wasm))]", false),
        ("#[cfg_attr(not(target_family = \"wasm\"), ignore)]", false),
        // #22552: every native host is one of the two families.
        ("#[cfg(any(unix, windows))]", true),
        ("#[cfg(any( windows , unix, ))]", true),
        (
            "#[cfg(any(target_family = \"unix\", target_family = \"windows\"))]",
            true,
        ),
        ("#[cfg(any(target_os = \"wasi\", unix, windows))]", true),
        ("#[cfg(all(test, any(unix, windows)))]", true),
        ("#[cfg(unix)]", false),
        ("#[cfg(windows)]", false),
        ("#[cfg(any(unix))]", false),
        ("#[cfg(any(unix, target_os = \"windows\"))]", false),
        ("#[cfg(any(unix, not(windows)))]", false),
        ("#[cfg(all(unix, windows))]", false),
        ("#[cfg(not(any(unix, windows)))]", false),
        (
            "#[cfg(any(unix, all(windows, feature = \"absent\")))]",
            false,
        ),
        ("#[cfg(any(unix, feature = \"windows\"))]", false),
        ("#[cfg_attr(any(unix, windows), ignore)]", false),
        // The marker is not a feature a gate can name.
        ("#[cfg(feature = \"cfg(native host build)\")]", false),
    ] {
        assert_eq!(
            test_gate_is_default_enabled(attribute, Some(&native)),
            expected,
            "{attribute}"
        );
        assert!(
            expected || !test_gate_is_default_enabled(attribute, Some(&configured)),
            "{attribute}"
        );
        if !attribute.contains("feature") {
            assert!(
                !test_gate_is_default_enabled(attribute, Some(&configured)),
                "a configured target build resolves no target gate: {attribute}"
            );
        }
    }
}

#[test]
fn the_feature_table_is_read_where_the_analyzed_sources_are_read() -> Result<(), Box<dyn Error>> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use std::sync::Arc;
    let gated = gated_item("#[cfg(feature = \"alloc\")]");
    let worktree_on = "\n[features]\ndefault = [\"alloc\"]\nalloc = []\n";
    let committed_off = "[package]\nname = \"wire\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ndefault = []\nalloc = []\n";
    let committed_on = "[package]\nname = \"wire\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ndefault = [\"alloc\"]\nalloc = []\n";
    let worktree_off = "\n[features]\ndefault = []\nalloc = []\n";
    // (worktree manifest, committed manifest, registered under the overlay)
    for (worktree, committed, expected) in [
        // A dirty manifest that turns the feature on does not credit the commit.
        (worktree_on, committed_off, 0),
        // A dirty manifest that turns it off does not hide the commit's default.
        (worktree_off, committed_on, 1),
    ] {
        let dir = temp_dir("doctest-overlay-features")?;
        package(&dir.0, worktree, &gated)?;
        let overlay = CommittedSourceOverlay::from_entries(
            &dir.0,
            [("Cargo.toml", Some(committed.as_bytes()))],
        );
        let registered = with_overlay(Some(Arc::new(overlay)), || {
            doctests(&dir.0, &["src/lib.rs"]).map(|found| found.len())
        })?;
        assert_eq!(registered, expected, "{worktree} / {committed}");
        // With no overlay the worktree manifest is the authority.
        let plain = doctests(&dir.0, &["src/lib.rs"])?.len();
        assert_eq!(plain, usize::from(worktree == worktree_on), "{worktree}");
    }
    Ok(())
}

#[test]
fn doc_examples_use_the_exact_package_at_the_analyzed_commit() -> Result<(), Box<dyn Error>> {
    use crate::analysis::committed_source::{probe, with_overlay};
    use crate::analysis::facts::member_crates::MemberCrates;
    use crate::testing::fixture_git::fixture_git_ok;
    use std::sync::Arc;

    let dir = temp_dir("doctest-overlay-packages")?;
    let root = &dir.0;
    let on = "[features]\ndefault = [\"slow\"]\nslow = []\n";
    let off = "[lib]\ndoctest = false\n[features]\nslow = []\n";
    let lib = format!("{WIRE}{GATED_EXAMPLE}#[cfg(feature = \"slow\")]\npub fn gated() {{}}\n");
    let outer = "[features]\ndefault = [\"slow\", \"outer_only\"]\nslow = []\nouter_only = []\n";
    package(root, outer, "")?;
    for (name, manifest) in [
        ("deleted", off),
        ("replaced", off),
        ("control", on),
        ("hidden", on),
    ] {
        package(&root.join(name), manifest, &lib)?;
    }
    fs::create_dir_all(root.join("untracked/src"))?;
    fs::write(root.join("untracked/src/lib.rs"), &lib)?;
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "committed library targets",
        ],
    )?;

    fs::remove_file(root.join("deleted/Cargo.toml"))?;
    fs::remove_file(root.join("hidden/Cargo.toml"))?;
    fixture_git_ok(root, &["rm", "-q", "replaced/Cargo.toml"])?;
    for name in ["untracked", "replaced"] {
        fs::copy(
            root.join("control/Cargo.toml"),
            root.join(name).join("Cargo.toml"),
        )?;
    }

    // Read the feature and the indexed fence lines separately. An ungated
    // fence can register even when feature resolution returns no defaults.
    let inspect = |name| -> Result<_, Box<dyn Error>> {
        let file = format!("{name}/src/lib.rs");
        let features = MemberCrates::new(root)
            .default_library_features(Path::new(&file))
            .unwrap_or_default();
        assert!(
            !features.contains("outer_only"),
            "{file} borrowed the outer package"
        );
        let fences: Vec<_> = doctests(root, &[&file])?
            .into_iter()
            .map(|(_, line, calls_owner)| (line, calls_owner))
            .collect();
        Ok((features.contains("slow"), fences))
    };
    let admitted = (true, vec![(3, true), (9, true)]);
    let refused = (false, vec![]);
    assert_eq!(inspect("deleted")?, refused);
    assert_eq!(inspect("hidden")?, refused);
    for name in ["untracked", "replaced", "control"] {
        assert_eq!(inspect(name)?, admitted, "worktree {name}");
    }

    let overlay = probe(root, None)?.ok_or("dirty Cargo manifests must produce an overlay")?;
    let historical = with_overlay(Some(Arc::new(overlay)), || {
        ["deleted", "untracked", "replaced", "control", "hidden"].map(inspect)
    });
    let observed: Result<Vec<_>, _> = historical.into_iter().collect();
    assert_eq!(
        observed?,
        [
            refused.clone(),
            refused.clone(),
            refused,
            admitted.clone(),
            admitted
        ]
    );
    Ok(())
}

/// An unchanged manifest uses the on-disk leg of the committed reader. Bound
/// that read itself, before handing bytes to the target and feature lookups.
#[test]
fn unchanged_doctest_manifest_is_read_under_the_metadata_limit() -> Result<(), Box<dyn Error>> {
    use crate::analysis::committed_source::read_cargo_manifest;
    use crate::bounded_input::MAX_METADATA_TOML_BYTES;
    let dir = temp_dir("doctest-manifest-limit")?;
    let root = &dir.0;
    let path = Path::new("Cargo.toml");
    let mut manifest = b"[package]\nname='wire'\nversion='0.1.0'\n#".to_vec();
    manifest.resize(usize::try_from(MAX_METADATA_TOML_BYTES)?, b' ');
    fs::write(root.join(path), &manifest)?;
    assert_eq!(
        read_cargo_manifest(root, path)?.as_deref(),
        Some(manifest.as_slice())
    );
    manifest.push(b' ');
    fs::write(root.join(path), &manifest)?;
    let error = read_cargo_manifest(root, path)
        .err()
        .ok_or("expected an oversized manifest read to fail")?;
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    Ok(())
}

/// #8780 (review of #14264): the package that owns a gated test file is
/// selected through the committed-source overlay, like its feature table.
#[test]
fn the_test_files_package_is_selected_where_the_analyzed_sources_are_read()
-> Result<(), Box<dyn Error>> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use crate::analysis::facts::member_crates::MemberCrates;
    use std::sync::Arc;
    const OUTER: &str = "[package]\nname = \"wire\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ndefault = [\"slow\"]\nslow = []\n";
    const INNER: &str = "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\nslow = []\n";
    let slow_is_default = |root: &Path, file: &str| {
        MemberCrates::new(root)
            .default_test_features(Path::new(file))
            .map(|features| features.contains("slow"))
    };

    // An uncommitted nested manifest does not hide the commit's package.
    let dir = temp_dir("test-gate-untracked-manifest")?;
    package(
        &dir.0,
        "\n[features]\ndefault = [\"slow\"]\nslow = []\n",
        "",
    )?;
    fs::create_dir_all(dir.0.join("tests"))?;
    fs::write(dir.0.join("tests/Cargo.toml"), INNER)?;
    let overlay = CommittedSourceOverlay::from_entries(
        &dir.0,
        [
            ("Cargo.toml", Some(OUTER.as_bytes())),
            ("tests/Cargo.toml", None),
        ],
    );
    let committed = with_overlay(Some(Arc::new(overlay)), || {
        slow_is_default(&dir.0, "tests/pin.rs")
    });
    assert_eq!(committed, Some(true), "the commit has one package");
    // With no overlay the worktree's nested package is the authority.
    assert_eq!(slow_is_default(&dir.0, "tests/pin.rs"), Some(false));

    // An uncommitted deletion of a nested manifest does not hand its test
    // the outer package's defaults.
    let dir = temp_dir("test-gate-deleted-manifest")?;
    package(
        &dir.0,
        "\n[features]\ndefault = [\"slow\"]\nslow = []\n",
        "",
    )?;
    fs::create_dir_all(dir.0.join("inner/tests"))?;
    let overlay = CommittedSourceOverlay::from_entries(
        &dir.0,
        [
            ("Cargo.toml", Some(OUTER.as_bytes())),
            ("inner/Cargo.toml", Some(INNER.as_bytes())),
        ],
    );
    let committed = with_overlay(Some(Arc::new(overlay)), || {
        slow_is_default(&dir.0, "inner/tests/pin.rs")
    });
    assert_eq!(
        committed,
        Some(false),
        "the commit's nested package owns it"
    );
    assert_eq!(slow_is_default(&dir.0, "inner/tests/pin.rs"), Some(true));
    Ok(())
}

const ENCLOSING_FEATURES: &str = "\n[features]\ndefault = [\"alloc\"]\nalloc = []\nextra = []\n";

/// Gates that refuse (a feature outside the default closure, in any shape)
/// and gates that admit, for the enclosing-gate controls below.
const REFUSING_GATES: [&str; 5] = [
    "#[cfg(feature = \"extra\")]",
    "#[cfg(any(feature = \"extra\", unix))]",
    "#[cfg(not(feature = \"alloc\"))]",
    "#[cfg(feature = \"undeclared\")]",
    "#[cfg_attr(docsrs, cfg(feature = \"alloc\"))]",
];
const ADMITTING_GATES: [&str; 3] = [
    "#[cfg(feature = \"alloc\")]",
    "#[cfg(doctest)]",
    "#[cfg(any(feature = \"extra\", feature = \"alloc\"))]",
];

fn registered_in_lib(lib: &str) -> Result<usize, Box<dyn Error>> {
    registered_with_manifest(ENCLOSING_FEATURES, lib)
}

#[test]
fn a_gate_on_an_enclosing_mod_gates_the_example() -> Result<(), Box<dyn Error>> {
    for gate in REFUSING_GATES {
        assert_eq!(
            registered_in_lib(&format!("{gate}\npub mod m {{\n{WIRE}}}\n"))?,
            0,
            "{gate}"
        );
        // Every level counts, not only the nearest.
        assert_eq!(
            registered_in_lib(&format!(
                "{gate}\npub mod outer {{\npub mod inner {{\n{WIRE}}}\n}}\n"
            ))?,
            0,
            "{gate} outer"
        );
    }
    for gate in ADMITTING_GATES {
        assert_eq!(
            registered_in_lib(&format!("{gate}\npub mod m {{\n{WIRE}}}\n"))?,
            1,
            "{gate}"
        );
    }
    // Control: no gate at all.
    assert_eq!(registered_in_lib(&format!("pub mod m {{\n{WIRE}}}\n"))?, 1);
    // Nested: the inner gate sits on the inner module only.
    assert_eq!(
        registered_in_lib(&format!(
            "pub mod outer {{\npub mod inner {{\n#![cfg(feature = \"extra\")]\n{WIRE}}}\n}}\n"
        ))?,
        0
    );
    // And on the outer module, around a clean inner one.
    assert_eq!(
        registered_in_lib(&format!(
            "pub mod outer {{\n#![cfg(feature = \"extra\")]\npub mod inner {{\n{WIRE}}}\n}}\n"
        ))?,
        0
    );
    // An inner `#![cfg(..)]` gates the module as an outer one does.
    for gate in REFUSING_GATES {
        let inner = gate.replacen("#[", "#![", 1);
        assert_eq!(
            registered_in_lib(&format!("pub mod m {{\n{inner}\n{WIRE}}}\n"))?,
            0,
            "{inner}"
        );
    }
    for gate in ADMITTING_GATES {
        let inner = gate.replacen("#[", "#![", 1);
        assert_eq!(
            registered_in_lib(&format!("pub mod m {{\n{inner}\n{WIRE}}}\n"))?,
            1,
            "{inner}"
        );
    }
    Ok(())
}

#[test]
fn a_gate_on_an_enclosing_impl_gates_the_example() -> Result<(), Box<dyn Error>> {
    for gate in REFUSING_GATES {
        assert_eq!(
            registered_in_lib(&format!("pub struct S;\n{gate}\nimpl S {{\n{WIRE}}}\n"))?,
            0,
            "{gate}"
        );
    }
    for gate in ADMITTING_GATES {
        assert_eq!(
            registered_in_lib(&format!("pub struct S;\n{gate}\nimpl S {{\n{WIRE}}}\n"))?,
            1,
            "{gate}"
        );
    }
    assert_eq!(
        registered_in_lib(&format!("pub struct S;\nimpl S {{\n{WIRE}}}\n"))?,
        1
    );
    // An inner gate in the impl body gates it too.
    assert_eq!(
        registered_in_lib(&format!(
            "pub struct S;\nimpl S {{\n#![cfg(feature = \"extra\")]\n{WIRE}}}\n"
        ))?,
        0
    );
    Ok(())
}

fn registered_through_mod_declaration(
    declaration: &str,
    file: &str,
) -> Result<usize, Box<dyn Error>> {
    let dir = temp_dir("doctest-enclosing-decl")?;
    package(&dir.0, ENCLOSING_FEATURES, declaration)?;
    fs::write(dir.0.join(file), WIRE)?;
    Ok(doctests(&dir.0, &["src/lib.rs", file])?.len())
}

#[test]
fn a_gate_on_the_mod_declaration_that_reaches_the_file_gates_the_example()
-> Result<(), Box<dyn Error>> {
    for gate in REFUSING_GATES {
        assert_eq!(
            registered_through_mod_declaration(
                &format!("{gate}\nmod wire_mod;\n"),
                "src/wire_mod.rs"
            )?,
            0,
            "{gate}"
        );
        // The `#[path]` form is the same declaration.
        assert_eq!(
            registered_through_mod_declaration(
                &format!("{gate}\n#[path = \"wire_mod.rs\"]\nmod wired;\n"),
                "src/wire_mod.rs",
            )?,
            0,
            "{gate} path"
        );
    }
    for gate in ADMITTING_GATES {
        assert_eq!(
            registered_through_mod_declaration(
                &format!("{gate}\nmod wire_mod;\n"),
                "src/wire_mod.rs"
            )?,
            1,
            "{gate}"
        );
    }
    assert_eq!(
        registered_through_mod_declaration("mod wire_mod;\n", "src/wire_mod.rs")?,
        1
    );
    Ok(())
}

#[test]
fn a_gate_on_a_declaring_file_or_a_chained_declaration_gates_the_example()
-> Result<(), Box<dyn Error>> {
    // Two levels: lib.rs declares `outer`, `outer.rs` declares `inner`.
    let dir = temp_dir("doctest-enclosing-chain")?;
    package(&dir.0, ENCLOSING_FEATURES, "mod outer;\n")?;
    fs::create_dir_all(dir.0.join("src/outer"))?;
    fs::write(dir.0.join("src/outer/inner.rs"), WIRE)?;
    // A resolved sibling, so a same-line `mod a;` is a real neighbour rather
    // than an unresolved edge that would refuse everything.
    fs::write(dir.0.join("src/outer/a.rs"), "")?;
    let files = [
        "src/lib.rs",
        "src/outer.rs",
        "src/outer/inner.rs",
        "src/outer/a.rs",
    ];
    for (outer, expected) in [
        ("mod inner;\n", 1),
        // A gate on the declaration of `inner` inside `outer.rs`.
        ("#[cfg(feature = \"extra\")]\nmod inner;\n", 0),
        // An inner gate on the declaring file.
        ("#![cfg(feature = \"extra\")]\nmod inner;\n", 0),
        ("#![cfg(feature = \"alloc\")]\nmod inner;\n", 1),
        // Another `mod` on the same line must not stand in for the gated one.
        ("mod a; #[cfg(feature = \"extra\")] mod inner;\n", 0),
        ("#[cfg(feature = \"extra\")] mod a; mod inner;\n", 1),
    ] {
        fs::write(dir.0.join("src/outer.rs"), outer)?;
        assert_eq!(doctests(&dir.0, &files)?.len(), expected, "{outer}");
    }
    Ok(())
}

/// The files are read on the worker pool; the registered examples must
/// still come out in file order and then line order, as a serial walk of
/// the index gives them.
#[test]
fn examples_of_many_files_register_in_file_then_line_order() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("doctest-many-files")?;
    let modules: Vec<String> = (0..24).map(|at| format!("m{at:02}")).collect();
    let lib: String = modules
        .iter()
        .map(|name| format!("pub mod {name};\n"))
        .collect();
    package(&dir.0, "", &lib)?;
    let mut files = vec!["src/lib.rs".to_string()];
    let mut expected: Doctests = Vec::new();
    for name in &modules {
        let example = |function: &str| {
            format!(
                "/// ```\n/// assert_eq!(wire::{name}::{function}(&[0, 1]), 1);\n/// ```\npub fn {function}(bytes: &[u8]) -> u16 {{\n    u16::from(bytes[1])\n}}\n"
            )
        };
        let source = format!("{}\n{}", example("read_u16"), example("read_low"));
        let path = format!("src/{name}.rs");
        fs::write(dir.0.join(&path), source)?;
        expected.push((format!("{path} - read_u16 (line 1)"), 1, true));
        expected.push((format!("{path} - read_low (line 8)"), 8, false));
        files.push(path);
    }
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    assert_eq!(doctests(&dir.0, &files)?, expected);
    Ok(())
}
