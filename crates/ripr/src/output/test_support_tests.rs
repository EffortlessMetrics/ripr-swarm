#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use std::path::{Path, PathBuf};

pub(crate) fn repo_root() -> Result<PathBuf, String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "failed to resolve repo root".to_string())
}

pub(crate) fn read_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| format!("read {} failed: {err}", path.display()))
}

/// Text of every table cell in `markdown` as a CommonMark renderer shows
/// it, one `Vec` per row, read back through a parser rather than by
/// matching emitted bytes. Raw HTML found anywhere is an error.
pub(crate) fn rendered_markdown_table_rows(markdown: &str) -> Result<Vec<Vec<String>>, String> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut rows = Vec::new();
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<String> = None;
    for event in Parser::new_ext(markdown, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => row = Some(Vec::new()),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                rows.push(row.take().ok_or("row end without start")?);
            }
            Event::Start(Tag::TableCell) => cell = Some(String::new()),
            Event::End(TagEnd::TableCell) => {
                let text = cell.take().ok_or("cell end without start")?;
                row.as_mut().ok_or("cell outside a row")?.push(text);
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                return Err(format!("raw HTML reached the report: {html}"));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(cell) = cell.as_mut() {
                    cell.push_str(&text);
                }
            }
            _ => {}
        }
    }
    Ok(rows)
}
