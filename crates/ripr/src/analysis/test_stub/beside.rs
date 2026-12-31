//! What the conditions beside the changed one must be for a test to notice
//! the change (#22540).
//!
//! In `a || b || c` with `a || b` changed, a true `c` decides the whole
//! condition and hides the change, so the fill-in for `c` asks for a false
//! one. Beside `&&` it is the false one that hides it.

use super::RepoSeam;
use super::boundary_reads::reads_parameter;
use super::expected_value::seam_node;
use super::{one_line, parse_clean_source_file};
use crate::analysis::seams::SeamKind;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast;

/// How every ask this module words ends; [`without_asks`] finds them by it.
const ENDING: &str = " (otherwise it hides the change)";
const START: &str = " so that `";

/// The ask for `binding`, an input the changed condition does not read:
/// `` so that `c` is false (otherwise it hides the change)``. Empty when no
/// condition beside the changed one reads it.
pub(super) fn ask(source: &str, seam: &RepoSeam, binding: &str) -> String {
    let needs: Vec<String> = parts(source, seam)
        .unwrap_or_default()
        .into_iter()
        .filter(|(part, _)| reads_parameter(source, seam.byte_offset(), part, binding))
        .map(|(part, value)| format!("`{}` is {value}", one_line(&part)))
        .collect();
    if needs.is_empty() {
        String::new()
    } else {
        format!(" so that {}{ENDING}", needs.join(" and "))
    }
}

/// `rendered` as an earlier ripr wrote it, without the asks above, or `None`
/// when it holds none.
pub(super) fn without_asks(rendered: &str) -> Option<String> {
    let mut text = rendered.to_string();
    while let Some(end) = text.find(ENDING) {
        let start = text[..end].rfind(START)?;
        text.replace_range(start..end + ENDING.len(), "");
    }
    (text != rendered).then_some(text)
}

/// Each condition joined to the changed one by `&&` or `||`, inside out, and
/// the value it needs. A `let` condition is no free boolean and is left out.
fn parts(source: &str, seam: &RepoSeam) -> Option<Vec<(String, bool)>> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let indexed = crate::analysis::facts::rust_source_text(source.as_bytes());
    let file = parse_clean_source_file(indexed.text.as_ref())?.tree();
    let mut child = seam_node(&file, seam)?;
    let mut parts = Vec::new();
    while let Some(parent) = child.parent() {
        if let Some(joined) = ast::BinExpr::cast(parent.clone()) {
            let ast::BinaryOp::LogicOp(op) = joined.op_kind()? else {
                break;
            };
            let part = [joined.lhs()?, joined.rhs()?]
                .into_iter()
                .find(|side| *side.syntax() != child)?;
            let holds_let = part
                .syntax()
                .descendants()
                .any(|node| ast::LetExpr::can_cast(node.kind()));
            if !holds_let {
                parts.push((part.syntax().text().to_string(), op == ast::LogicOp::And));
            }
        } else if !ast::ParenExpr::can_cast(parent.kind())
            && !ast::PrefixExpr::can_cast(parent.kind())
        {
            break;
        }
        child = parent;
    }
    Some(parts)
}
