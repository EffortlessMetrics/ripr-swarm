//! Pre-parse nesting budgets for the Python preview adapter (#4109).
//!
//! `rustpython_parser` is recursive in bracket nesting. A discovered file with
//! deep bracket nesting overflows the process stack before any finding can be
//! emitted, including when that file is not in the diff. This scanner refuses
//! the file first.
//!
//! Brackets inside comments are ignored. Brackets inside string literals are
//! counted: that over-declines a literal full of brackets (fail-closed) and
//! still sees f-string expressions, which the parser recurses into. A `#`
//! inside a string must not be treated as a comment, or the rest of the line
//! — including real nesting — would be skipped.
//!
//! The same pass also estimates syntax-tree depth that brackets do not show.
//! The LR parser builds `x + 1 + 1 + ...`, `not not ... x`, attribute/call
//! chains and `elif` chains without deep recursion, but the result is one AST
//! level per operator or `elif`. Both the source-fact walker and the AST's
//! own `Drop` recurse per level, so a long enough chain aborts the process
//! after the parse succeeds. The tree estimate refuses such a file before it
//! is parsed, so neither the walker nor the drop ever sees the deep tree.
//! f-string replacement fields are estimated as code, because the parser
//! re-parses each field into a full expression, and a bare `\r` ends a line
//! just as `\n` and `\r\n` do.

pub(in crate::analysis::language::python) const MAX_PYTHON_PARSE_NESTING_DEPTH: usize = 128;

/// Maximum estimated syntax-tree depth accepted for a parse.
///
/// Measured on Linux debug builds with a 2 MiB thread stack: source-fact
/// extraction overflowed at roughly 1,900 levels of operator, unary,
/// attribute, call, ternary, lambda or `elif` nesting (about 1 KiB of stack
/// per level); the AST drop alone overflowed at roughly 13,000 levels. The
/// budget keeps a wide margin under a 1 MiB main-thread stack (Windows) and
/// larger debug frames, while real code rarely chains more than a few dozen
/// operators in one comma-separated operand or a few dozen `elif` arms.
pub(in crate::analysis::language::python) const MAX_PYTHON_PARSE_TREE_DEPTH: usize = 256;

pub(in crate::analysis::language::python) fn nesting_budget_reason(source: &str) -> Option<String> {
    match scan_nesting(
        source,
        MAX_PYTHON_PARSE_NESTING_DEPTH,
        MAX_PYTHON_PARSE_TREE_DEPTH,
    ) {
        Some(Exceeded::Brackets) => Some(format!(
            "parse_budget: nesting depth exceeded {MAX_PYTHON_PARSE_NESTING_DEPTH}"
        )),
        Some(Exceeded::Tree) => Some(format!(
            "parse_budget: syntax tree depth estimate exceeded {MAX_PYTHON_PARSE_TREE_DEPTH}"
        )),
        None => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exceeded {
    Brackets,
    Tree,
}

enum ScanMode {
    Code,
    Comment,
    String {
        quote: u8,
        triple: bool,
        raw: bool,
        format: bool,
        escaped: bool,
        field: Option<Field>,
    },
}

/// An open f-string replacement field.
#[derive(Clone, Copy)]
struct Field {
    /// First byte after the opening `{`.
    start: usize,
    /// Open `{` inside the field, counting the opening one.
    braces: usize,
    /// Quote of a string literal open inside the field.
    quote: Option<u8>,
}

/// f-strings nested inside replacement fields deeper than this are refused
/// rather than scanned by further recursion. Python's own quote rules keep
/// real code to a handful of levels.
const MAX_FSTRING_FIELD_NESTING: usize = 8;

/// Lexical estimate of how deep the parsed AST will be.
///
/// This is an upper-leaning approximation, not a parse. Within one operand
/// segment, every binary operator and ternary `if` nests the whole left side
/// one level deeper (`ops`), while prefix operators (`not`, unary `-`/`+`/`~`,
/// `await`, `lambda`, star-args) and trailers (`.attr`, calls, subscripts)
/// deepen only the operand they belong to (`operand`). Tokens that separate
/// sibling operands (`,`, `;`, `=`, comparison operators, `and`, `or`, `in`,
/// `is`) and logical line ends start a new segment, so long flat literals and
/// sequential statements stay cheap. Each open code bracket saves the
/// enclosing segment, and on close the bracket's deepest content becomes a
/// trailer of the enclosing operand. Statement nesting is the indentation
/// depth plus the length of each open `elif` chain, because every `elif` is
/// parsed as an `If` nested in the previous arm's `orelse`.
#[derive(Clone, Copy, Default)]
struct Segment {
    /// Binary operators and ternaries applied so far in this operand run.
    ops: usize,
    /// Deepest finished operand in this run.
    max_operand: usize,
    /// Prefix and trailer depth of the operand being read.
    operand: usize,
    /// Deepest finished sibling run inside the current bracket.
    siblings: usize,
    /// The previous significant token ended an operand, so a following
    /// `-`/`+`/`*` is binary rather than prefix.
    after_operand: bool,
    /// `lambda` parameter lists still open (awaiting their `:`). Their `,`
    /// and `=` separate parameters, not sibling operands, so the lambda's
    /// prefix depth must survive them.
    lambda_params: usize,
}

impl Segment {
    fn depth(&self) -> usize {
        self.ops + self.max_operand.max(self.operand)
    }

    fn deepest(&self) -> usize {
        self.siblings.max(self.depth())
    }

    fn binary(&mut self) {
        self.ops += 1;
        self.max_operand = self.max_operand.max(self.operand);
        self.operand = 0;
        self.after_operand = false;
    }

    fn prefix(&mut self) {
        self.operand += 1;
        self.after_operand = false;
    }

    fn separator(&mut self) {
        if self.lambda_params > 0 {
            self.after_operand = false;
            return;
        }
        *self = Self {
            siblings: self.deepest(),
            ..Self::default()
        };
    }
}

struct TreeEstimate {
    /// Enclosing segment saved at each open code bracket.
    brackets: Vec<Segment>,
    /// Sum of each saved segment's depth plus one per open bracket.
    saved: usize,
    current: Segment,
    /// Open indentation levels as (width, `elif` arms seen at that level).
    indents: Vec<(usize, usize)>,
    /// `indents.len()` plus every open `elif` count.
    statements: usize,
    /// The next significant token starts a logical line.
    line_start: bool,
}

impl TreeEstimate {
    fn new() -> Self {
        Self {
            brackets: Vec::new(),
            saved: 0,
            current: Segment::default(),
            indents: Vec::new(),
            statements: 0,
            line_start: true,
        }
    }

    fn depth(&self) -> usize {
        self.statements + self.saved + self.current.depth()
    }

    fn open(&mut self) {
        self.saved += self.current.depth() + 1;
        self.brackets.push(self.current);
        self.current = Segment::default();
    }

    fn close(&mut self) {
        let inner = self.current.deepest();
        if let Some(outer) = self.brackets.pop() {
            self.saved -= outer.depth() + 1;
            self.current = outer;
        }
        self.current.operand = self.current.operand.max(inner) + 1;
        self.current.after_operand = true;
    }

    fn operand(&mut self) {
        self.current.after_operand = true;
    }

    fn logical_line_end(&mut self) {
        if self.brackets.is_empty() {
            self.current = Segment::default();
            self.line_start = true;
        }
    }

    fn indentation(&mut self, width: usize) {
        while let Some(&(level, elifs)) = self.indents.last() {
            if level <= width {
                break;
            }
            self.indents.pop();
            self.statements -= 1 + elifs;
        }
        if self.indents.last().is_none_or(|&(level, _)| level < width) {
            self.indents.push((width, 0));
            self.statements += 1;
        }
    }

    /// First significant token of a logical line: an `elif` extends the open
    /// chain at this indentation, `else` keeps it, anything else ends it.
    fn statement_start(&mut self, word: &[u8]) {
        self.line_start = false;
        let Some(level) = self.indents.last_mut() else {
            return;
        };
        match word {
            b"elif" => {
                level.1 += 1;
                self.statements += 1;
            }
            b"else" => {}
            _ => {
                self.statements -= level.1;
                level.1 = 0;
            }
        }
    }

    fn word(&mut self, word: &[u8]) {
        match word {
            b"not" | b"await" => self.current.prefix(),
            b"lambda" => {
                self.current.prefix();
                self.current.lambda_params += 1;
            }
            b"if" => self.current.binary(),
            b"else" => {
                self.current.max_operand = self.current.max_operand.max(self.current.operand);
                self.current.operand = 0;
                self.current.after_operand = false;
            }
            b"and" | b"or" | b"in" | b"is" => self.current.separator(),
            _ => self.operand(),
        }
    }
}

fn scan_nesting(source: &str, bracket_budget: usize, tree_budget: usize) -> Option<Exceeded> {
    scan_bytes(source.as_bytes(), bracket_budget, tree_budget, 0)
}

/// Scan `bytes` as module code, or, when `field_nesting > 0`, as the text of
/// an f-string replacement field `field_nesting` levels deep. A field is
/// parsed like the inside of a bracket: line ends do not end its expression.
fn scan_bytes(
    bytes: &[u8],
    bracket_budget: usize,
    tree_budget: usize,
    field_nesting: usize,
) -> Option<Exceeded> {
    let mut index = 0usize;
    let mut mode = ScanMode::Code;
    let mut depth = 0usize;
    // Bracket depth when the open string began. Brackets inside a string
    // literal are counted while it is open (so a deep literal still declines),
    // but a literal cannot leave a bracket open for the code after it, so the
    // depth returns here when the string closes.
    let mut string_base = 0usize;
    let mut tree = TreeEstimate::new();
    if field_nesting > 0 {
        tree.line_start = false;
        tree.open();
    }
    while index < bytes.len() {
        let byte = bytes[index];
        match mode {
            ScanMode::Comment => {
                if byte == b'\n' || (byte == b'\r' && bytes.get(index + 1) != Some(&b'\n')) {
                    mode = ScanMode::Code;
                    tree.logical_line_end();
                }
                index += 1;
            }
            ScanMode::String {
                quote,
                triple,
                raw,
                format,
                escaped,
                field,
            } => {
                if note_bracket(byte, &mut depth, bracket_budget) {
                    return Some(Exceeded::Brackets);
                }
                // `\{` in an f-string still opens a replacement field.
                let escaped = escaped && !(format && byte == b'{');
                if !raw && escaped {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        format,
                        escaped: false,
                        field,
                    };
                    index += 1;
                    continue;
                }
                if !raw && byte == b'\\' {
                    mode = ScanMode::String {
                        quote,
                        triple,
                        raw,
                        format,
                        escaped: true,
                        field,
                    };
                    index += 1;
                    continue;
                }
                if byte == quote && raw_quote_can_terminate(bytes, index, raw) {
                    let closing = if triple { 3 } else { 1 };
                    if bytes
                        .get(index..index + closing)
                        .is_some_and(|run| run.iter().all(|&next| next == quote))
                    {
                        // A field left open by the closing quote is still
                        // scanned, so it cannot hide an operator chain.
                        if let Some(open) = field
                            && field_exceeds(
                                bytes,
                                open.start,
                                index,
                                &tree,
                                tree_budget,
                                field_nesting,
                            )
                        {
                            return Some(Exceeded::Tree);
                        }
                        depth = string_base;
                        mode = ScanMode::Code;
                        index += closing;
                        continue;
                    }
                }
                let mut step = 1;
                let mut field = field;
                if format {
                    match fstring_byte(bytes, index, field) {
                        FieldStep::Literal(consumed) => step = consumed,
                        FieldStep::Open(next) => field = next,
                        FieldStep::Closed(start) => {
                            if field_exceeds(bytes, start, index, &tree, tree_budget, field_nesting)
                            {
                                return Some(Exceeded::Tree);
                            }
                            field = None;
                        }
                    }
                }
                mode = ScanMode::String {
                    quote,
                    triple,
                    raw,
                    format,
                    escaped: false,
                    field,
                };
                index += step;
            }
            ScanMode::Code => {
                if tree.line_start {
                    let width = leading_whitespace(bytes, index);
                    let next = bytes.get(index + width).copied();
                    if matches!(next, None | Some(b'\n' | b'\r' | b'#' | b'\\')) {
                        // Blank, comment-only or continuation-only line:
                        // not a statement, so indentation is unchanged.
                        index += width;
                        if next == Some(b'#') {
                            mode = ScanMode::Comment;
                            index += 1;
                        } else if next.is_some() {
                            index += 1;
                        }
                        continue;
                    }
                    tree.indentation(width);
                    index += width;
                    let word_end = identifier_end(bytes, index);
                    tree.statement_start(&bytes[index..word_end]);
                    if tree.depth() > tree_budget {
                        return Some(Exceeded::Tree);
                    }
                    continue;
                }
                if byte == b'#' {
                    mode = ScanMode::Comment;
                    index += 1;
                    continue;
                }
                if byte == b'\'' || byte == b'"' {
                    let triple = index + 2 < bytes.len()
                        && bytes[index + 1] == byte
                        && bytes[index + 2] == byte;
                    let (raw, format) = string_prefix(bytes, index);
                    string_base = depth;
                    mode = ScanMode::String {
                        quote: byte,
                        triple,
                        raw,
                        format,
                        escaped: false,
                        field: None,
                    };
                    tree.operand();
                    index += if triple { 3 } else { 1 };
                    continue;
                }
                if note_bracket(byte, &mut depth, bracket_budget) {
                    return Some(Exceeded::Brackets);
                }
                let word_end = identifier_end(bytes, index);
                if word_end > index {
                    tree.word(&bytes[index..word_end]);
                    index = word_end;
                } else {
                    index += tree_token(&mut tree, bytes, index);
                }
                if tree.depth() > tree_budget {
                    return Some(Exceeded::Tree);
                }
            }
        }
    }
    None
}

enum FieldStep {
    /// Literal f-string text; the number of bytes consumed (`{{` and `}}`
    /// are one literal brace each).
    Literal(usize),
    /// Still inside (or just entered) a replacement field.
    Open(Option<Field>),
    /// The field starting at this byte just closed at the current `}`.
    Closed(usize),
}

/// Track replacement fields through one f-string byte. String literals
/// inside a field are skipped so their braces do not close the field early.
fn fstring_byte(bytes: &[u8], index: usize, field: Option<Field>) -> FieldStep {
    let byte = bytes[index];
    let Some(mut open) = field else {
        return match byte {
            b'{' | b'}' if bytes.get(index + 1) == Some(&byte) => FieldStep::Literal(2),
            b'{' => FieldStep::Open(Some(Field {
                start: index + 1,
                braces: 1,
                quote: None,
            })),
            _ => FieldStep::Literal(1),
        };
    };
    match (open.quote, byte) {
        (Some(inner), _) if byte == inner => open.quote = None,
        (Some(_), _) => {}
        (None, b'\'' | b'"') => open.quote = Some(byte),
        (None, b'{') => open.braces += 1,
        (None, b'}') if open.braces == 1 => return FieldStep::Closed(open.start),
        (None, b'}') => open.braces -= 1,
        (None, _) => {}
    }
    FieldStep::Open(Some(open))
}

/// Estimate one replacement field `bytes[start..end]` as code nested inside
/// the f-string's own position in the tree.
fn field_exceeds(
    bytes: &[u8],
    start: usize,
    end: usize,
    tree: &TreeEstimate,
    tree_budget: usize,
    field_nesting: usize,
) -> bool {
    if field_nesting >= MAX_FSTRING_FIELD_NESTING {
        return true;
    }
    let Some(text) = bytes.get(start..end) else {
        return false;
    };
    // Brackets in the field were already counted by the string scan.
    scan_bytes(
        text,
        usize::MAX,
        tree_budget.saturating_sub(tree.depth()),
        field_nesting + 1,
    ) == Some(Exceeded::Tree)
}

/// Apply one non-identifier code byte to the tree estimate and return how
/// many bytes it consumed.
fn tree_token(tree: &mut TreeEstimate, bytes: &[u8], index: usize) -> usize {
    let byte = bytes[index];
    match byte {
        b'(' | b'[' | b'{' => tree.open(),
        b')' | b']' | b'}' => tree.close(),
        b',' | b';' | b'=' | b'!' => tree.current.separator(),
        b':' if tree.current.lambda_params > 0 => {
            // Ends the innermost open lambda parameter list.
            tree.current.lambda_params -= 1;
            tree.current.after_operand = false;
        }
        b'<' | b'>' => {
            if bytes.get(index + 1) == Some(&byte) {
                // `<<` / `>>` are binary operators.
                tree.current.binary();
                return 2;
            }
            // Comparisons are one flat node over sibling operands.
            tree.current.separator();
        }
        b'*' | b'/' if bytes.get(index + 1) == Some(&byte) => {
            // `**` / `//` are one operator (or `**kwargs`).
            binary_or_prefix(tree);
            return 2;
        }
        b'+' | b'-' | b'*' | b'/' | b'%' | b'@' | b'&' | b'|' | b'^' => binary_or_prefix(tree),
        b'~' => tree.current.prefix(),
        b'.' if tree.current.after_operand => tree.current.operand += 1,
        b'0'..=b'9' => tree.operand(),
        b'\n' if !line_is_continued(bytes, index) => tree.logical_line_end(),
        // A bare `\r` ends a line; in `\r\n` the `\n` does.
        b'\r' if bytes.get(index + 1) != Some(&b'\n') && !line_is_continued(bytes, index) => {
            tree.logical_line_end();
        }
        _ => {}
    }
    1
}

/// A backslash before the line end (`\n`, bare `\r`, or `\r\n`) joins lines.
fn line_is_continued(bytes: &[u8], newline: usize) -> bool {
    newline > 0 && bytes[newline - 1] == b'\\'
        || newline > 1 && bytes[newline - 1] == b'\r' && bytes[newline - 2] == b'\\'
}

fn binary_or_prefix(tree: &mut TreeEstimate) {
    if tree.current.after_operand {
        tree.current.binary();
    } else {
        tree.current.prefix();
    }
}

fn leading_whitespace(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\x0c'))
        .count()
}

/// End of the identifier (or keyword) starting at `start`; `start` itself
/// when no identifier starts there. Non-ASCII bytes are identifier bytes.
fn identifier_end(bytes: &[u8], start: usize) -> usize {
    match bytes.get(start) {
        Some(byte) if byte.is_ascii_alphabetic() || *byte == b'_' || !byte.is_ascii() => {}
        _ => return start,
    }
    let mut end = start;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || !bytes[end].is_ascii())
    {
        end += 1;
    }
    end
}

fn note_bracket(byte: u8, depth: &mut usize, budget: usize) -> bool {
    match byte {
        b'(' | b'[' | b'{' => {
            *depth += 1;
            *depth > budget
        }
        b')' | b']' | b'}' => {
            *depth = depth.saturating_sub(1);
            false
        }
        _ => false,
    }
}

/// Raw strings keep a quote that is preceded by an odd number of backslashes.
/// Non-raw escapes are consumed before this check, so they always terminate.
fn raw_quote_can_terminate(bytes: &[u8], index: usize, raw: bool) -> bool {
    if !raw {
        return true;
    }
    let mut slashes = 0usize;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        slashes += 1;
        cursor -= 1;
    }
    slashes.is_multiple_of(2)
}

/// Whether a string's prefix makes it raw and whether it makes it an
/// f-string. Letters glued to a longer identifier are not a prefix.
fn string_prefix(bytes: &[u8], quote_index: usize) -> (bool, bool) {
    let mut start = quote_index;
    while start > 0
        && matches!(
            bytes[start - 1],
            b'r' | b'R' | b'u' | b'U' | b'b' | b'B' | b'f' | b'F'
        )
    {
        start -= 1;
    }
    if start > 0 {
        let previous = bytes[start - 1];
        if previous.is_ascii_alphanumeric() || previous == b'_' || !previous.is_ascii() {
            return (false, false);
        }
    }
    let prefix = &bytes[start..quote_index];
    (
        prefix.iter().any(|byte| matches!(byte, b'r' | b'R')),
        prefix.iter().any(|byte| matches!(byte, b'f' | b'F')),
    )
}

#[cfg(test)]
mod tests;
