//! Previous relevant lines for the three upward walks (#16443).
//!
//! An ordinary statement blocks earlier siblings, even if the guard reader
//! cannot interpret it. A masked header also blocks a guard walk, but the
//! early-return reader ignores all masked text. Keep the two stacks separate.

use super::super::arm_activation::strip_comment;
use super::super::guard_activation::masked_header_opens_string;
use super::LineIndex;

#[derive(Default, Clone, Copy)]
pub(super) struct Links {
    outer: Option<usize>,
    sibling: Option<usize>,
    block: Option<usize>,
    exit: Option<usize>,
}

impl LineIndex {
    fn links(&self, line: usize) -> Option<&Links> {
        self.guards.get_or_init(|| self.guard_links()).get(line)
    }

    pub(in super::super) fn enclosing_line(&self, line: usize) -> Option<usize> {
        self.links(line)?.outer
    }

    pub(in super::super) fn previous_sibling(&self, line: usize) -> Option<usize> {
        self.links(line)?.sibling
    }

    /// The nearest earlier statement with less indentation, multi-line string
    /// headers skipped.
    pub(in super::super) fn enclosing_statement(&self, line: usize) -> Option<usize> {
        self.links(line)?.block
    }

    pub(in super::super) fn preceding_exit(&self, line: usize) -> Option<usize> {
        self.links(line)?.exit
    }

    fn guard_links(&self) -> Vec<Links> {
        let mut links = vec![Links::default(); self.len()];
        let mut guards = Vec::new();
        let mut statements = Vec::new();
        let mut code = Vec::new();
        for (i, link) in links.iter_mut().enumerate() {
            let text = self.line(i).unwrap_or_default().trim();
            let (masked, starts_in_code) = self.triple[i];
            let visible = !masked && !text.is_empty() && !text.starts_with('#');
            let barrier = masked_header_opens_string(text, masked, starts_in_code);
            (link.outer, link.sibling) = self.predecessors(&mut guards, i, visible || barrier);
            (link.block, link.exit) = self.predecessors(&mut statements, i, visible);
            if visible {
                code.push(i);
            }
        }

        // The exit links initially visit every preceding statement at this
        // depth. Bypass non-exits in source order, once per line.
        let exits = self.exiting_branches(&code);
        for i in 0..links.len() {
            if let Some(prev) = links[i].exit
                && !exits[prev]
            {
                links[i].exit = links[prev].exit;
            }
        }
        links
    }

    /// One line per open indentation level. A comment or string can be
    /// queried, but its indentation must not close a block for later lines.
    fn predecessors(
        &self,
        stack: &mut Vec<usize>,
        i: usize,
        visible: bool,
    ) -> (Option<usize>, Option<usize>) {
        let depth = self.indents[i];
        let split = if visible {
            let mut split = stack.len();
            while split > 0 && self.indents[stack[split - 1]] >= depth {
                split -= 1;
            }
            split
        } else {
            stack.partition_point(|&line| self.indents[line] < depth)
        };
        let outer = stack[..split].last().copied();
        let sibling = stack
            .get(split)
            .copied()
            .filter(|&line| self.indents[line] == depth);
        if visible {
            stack.truncate(split);
            stack.push(i);
        }
        (outer, sibling)
    }

    /// Walk backwards so the stack gives the first following line that is
    /// no deeper than the header. The visible lines in between are its body.
    fn exiting_branches(&self, code: &[usize]) -> Vec<bool> {
        let mut exits = vec![false; self.len()];
        let mut next: Vec<usize> = Vec::new();
        for (position, &line) in code.iter().enumerate().rev() {
            while next
                .last()
                .is_some_and(|&p| self.indents[code[p]] > self.indents[line])
            {
                next.pop();
            }
            let end = next.last().copied().unwrap_or(code.len());
            next.push(position);
            // A trailing comment on the header is not part of the condition.
            let header = strip_comment(self.line(line).unwrap_or_default().trim()).trim_end();
            if !header.starts_with("if ") || !header.ends_with(':') || end == position + 1 {
                continue;
            }
            if let Some(&after) = code.get(end) {
                let text = self.line(after).unwrap_or_default().trim();
                if text.starts_with("elif ") || text.starts_with("else") {
                    continue;
                }
            }
            let first = code[position + 1];
            let last = code[end - 1];
            let tail = self.line(last).unwrap_or_default().trim();
            exits[line] = self.indents[first] == self.indents[last]
                && (matches!(tail, "return" | "raise")
                    || tail.starts_with("return ")
                    || tail.starts_with("raise "));
        }
        exits
    }
}
