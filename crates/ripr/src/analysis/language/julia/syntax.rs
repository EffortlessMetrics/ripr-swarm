//! RIPR-owned Julia syntax tree.
//!
//! The parser crate is an implementation detail of this file: everything the
//! adapter reads is the [`Ex`] tree below. Nesting is bounded before the
//! parser runs because its recursion is not.

use fatou_parser::syntax::{SyntaxElement, SyntaxKind as K, SyntaxNode};
use std::ops::Range;
use std::sync::Arc;

/// Deepest bracket nesting handed to the parser. The parser's cost grows
/// exponentially with nested square brackets and it aborts on extreme depth.
const MAX_BRACKET_DEPTH: usize = 64;
const MAX_SQUARE_DEPTH: usize = 9;
/// Keywords that can nest, less the `end`s seen. `return` and `where` need no
/// `end`, so ordinary files climb slowly; none measured comes near this.
const MAX_OPEN_WORDS: usize = 6_000;
const MAX_CHAIN: usize = 6_000;
/// The parser recurses once per level, so it gets its own stack.
const PARSER_STACK: usize = 256 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 2_000_000;
/// Deepest converted tree; block nesting is not bracket nesting.
const MAX_TREE_DEPTH: usize = 400;

pub(super) type Span = Range<usize>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lit {
    Int,
    Float,
    Str,
    Char,
    Bool,
}

#[derive(Clone, Debug)]
pub(super) struct Param {
    pub(super) name: Option<String>,
    pub(super) ty: Option<Ex>,
    pub(super) default: Option<Ex>,
    pub(super) vararg: bool,
}

/// One definition: `function f(..) .. end`, `f(..) = ..`.
#[derive(Clone, Debug)]
pub(super) struct Def {
    /// `None` for a name built by interpolation or for a callable object.
    pub(super) name: Option<String>,
    pub(super) qualifier: Option<String>,
    pub(super) params: Vec<Param>,
    pub(super) keywords: Vec<Param>,
    /// `where` variables with their upper bound when one is written.
    pub(super) wheres: Vec<(String, Option<Ex>)>,
    pub(super) signature: Span,
    pub(super) body: Option<Ex>,
}

#[derive(Clone, Debug)]
pub(super) struct Call {
    pub(super) callee: Ex,
    pub(super) args: Vec<Ex>,
    pub(super) keywords: Vec<(Option<String>, Ex)>,
    pub(super) broadcast: bool,
    pub(super) splat: bool,
    pub(super) do_body: Option<(Vec<Param>, Ex)>,
}

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Lit(Lit, String),
    Name(String),
    Symbol(String),
    Field(Ex, String),
    Call(Box<Call>),
    /// Operators, comparisons, `&&`/`||`, `isa`, `in`.
    Binary(String, Ex, Ex),
    Chain(Vec<Ex>, Vec<String>),
    Unary(String, Ex),
    If(Ex, Ex, Option<Ex>),
    Block(Vec<Ex>),
    Tuple(Vec<Ex>),
    Vect(Vec<Ex>),
    /// Elements of a two-dimensional literal, row by row.
    Matrix(Vec<Ex>),
    /// `base[args]`, including typed literals such as `Int[1, 2]`.
    Index(Ex, Vec<Ex>),
    /// `[body for bindings]`; the flag is set when a filter is present.
    Comprehension(Ex, Vec<(Ex, Ex)>, bool),
    Range(Vec<Ex>),
    /// `T{A, B}`.
    Curly(Ex, Vec<Ex>),
    Annot(Option<Ex>, Ex),
    Assign(String, Ex, Ex),
    Return(Option<Ex>),
    For(Vec<(Ex, Ex)>, Ex),
    While(Ex, Ex),
    Def(Box<Def>),
    /// Macro name without `@` or module, then arguments.
    Macro(String, Vec<Ex>),
    Module(String, Ex),
    /// Name, supertype, field annotations, block.
    Struct(String, Option<Ex>, Vec<Param>, Ex),
    Abstract(String, Option<Ex>),
    Const(Ex),
    /// `using`/`import`: (is_using, module path, selected (name, alias), module alias).
    Import(bool, String, Vec<(String, String)>, Option<String>),
    Export(Vec<String>),
    Jump,
    Quote(Vec<Ex>),
    Other(Vec<Ex>),
}

#[derive(Clone, Debug)]
pub(super) struct Ex {
    pub(super) span: Span,
    pub(super) kind: Arc<Kind>,
}

impl Ex {
    fn new(span: Span, kind: Kind) -> Self {
        Self {
            span,
            kind: Arc::new(kind),
        }
    }

    pub(super) fn name(&self) -> Option<&str> {
        match &*self.kind {
            Kind::Name(name) => Some(name),
            _ => None,
        }
    }

    /// Visits this node and every descendant, parents first.
    pub(super) fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Ex)) {
        visit(self);
        self.children(&mut |child| child.walk(visit));
    }

    /// Calls `visit` for each direct child expression.
    pub(super) fn children<'a>(&'a self, visit: &mut dyn FnMut(&'a Ex)) {
        fn params<'a>(list: &'a [Param], visit: &mut dyn FnMut(&'a Ex)) {
            for param in list {
                param.ty.iter().for_each(&mut *visit);
                param.default.iter().for_each(&mut *visit);
            }
        }
        match &*self.kind {
            Kind::Lit(..)
            | Kind::Name(_)
            | Kind::Symbol(_)
            | Kind::Import(..)
            | Kind::Export(_)
            | Kind::Jump => {}
            Kind::Field(base, _) | Kind::Unary(_, base) | Kind::Const(base) => visit(base),
            Kind::Call(call) => {
                visit(&call.callee);
                call.args.iter().for_each(&mut *visit);
                call.keywords.iter().for_each(|(_, value)| visit(value));
                if let Some((list, body)) = &call.do_body {
                    params(list, visit);
                    visit(body);
                }
            }
            Kind::Binary(_, lhs, rhs) | Kind::Assign(_, lhs, rhs) | Kind::While(lhs, rhs) => {
                visit(lhs);
                visit(rhs);
            }
            Kind::Chain(list, _)
            | Kind::Block(list)
            | Kind::Tuple(list)
            | Kind::Vect(list)
            | Kind::Matrix(list)
            | Kind::Range(list)
            | Kind::Macro(_, list)
            | Kind::Quote(list)
            | Kind::Other(list) => list.iter().for_each(visit),
            Kind::If(cond, then, other) => {
                visit(cond);
                visit(then);
                other.iter().for_each(visit);
            }
            Kind::Comprehension(body, bindings, _) => {
                visit(body);
                for (var, iter) in bindings {
                    visit(var);
                    visit(iter);
                }
            }
            Kind::Curly(base, list) | Kind::Index(base, list) => {
                visit(base);
                list.iter().for_each(visit);
            }
            Kind::Annot(base, ty) => {
                base.iter().for_each(&mut *visit);
                visit(ty);
            }
            Kind::Return(value) => value.iter().for_each(visit),
            Kind::For(bindings, body) => {
                for (var, iter) in bindings {
                    visit(var);
                    visit(iter);
                }
                visit(body);
            }
            Kind::Def(def) => {
                params(&def.params, visit);
                params(&def.keywords, visit);
                def.wheres
                    .iter()
                    .filter_map(|(_, b)| b.as_ref())
                    .for_each(&mut *visit);
                def.body.iter().for_each(visit);
            }
            Kind::Module(_, body) => visit(body),
            Kind::Struct(_, parent, fields, body) => {
                parent.iter().for_each(&mut *visit);
                params(fields, visit);
                visit(body);
            }
            Kind::Abstract(_, parent) => parent.iter().for_each(visit),
        }
    }
}

/// A parsed file, or the reason it could not be read whole.
pub(super) struct Parsed {
    pub(super) root: Ex,
    /// The parser reported a problem, so nesting in this file is not trusted.
    pub(super) damaged: bool,
}

pub(super) fn parse(text: &str) -> Result<Parsed, String> {
    if text.len() > MAX_FILE_BYTES {
        return Err(format!("file is larger than {MAX_FILE_BYTES} bytes"));
    }
    // A byte-order mark is not Julia source; blank it so offsets still agree.
    let blanked;
    let text = if text.starts_with('\u{feff}') {
        blanked = text.replacen('\u{feff}', "   ", 1);
        blanked.as_str()
    } else {
        text
    };
    if nesting_exceeds_bound(text) {
        return Err("brackets are nested too deeply to parse safely".to_string());
    }
    let read = || {
        let output = fatou_parser::parser::parse(text);
        let damaged = !output.diagnostics.is_empty()
            || output.cst.descendants().any(|node| node.kind() == K::ERROR);
        let mut too_deep = false;
        let root = Converter {
            too_deep: &mut too_deep,
        }
        .block(&output.cst, 0);
        (root, damaged, too_deep)
    };
    let parsed = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(PARSER_STACK)
            .spawn_scoped(scope, read)
            .map(|handle| handle.join())
    });
    let parsed = parsed.map_err(|error| format!("no thread for the Julia parser: {error}"))?;
    match parsed {
        Ok((_, _, true)) => Err("statements are nested too deeply to read safely".to_string()),
        Ok((root, damaged, false)) => Ok(Parsed { root, damaged }),
        Err(_) => Err("the Julia parser failed on this file".to_string()),
    }
}

/// Over-counts rather than parses: strings and comments count too, so the only
/// possible error is refusing an unusual file.
fn nesting_exceeds_bound(text: &str) -> bool {
    let (mut round, mut square) = (0usize, 0usize);
    let mut in_comment = false;
    // Operators since the last line that could end an expression.
    let mut chain = 0usize;
    let mut previous = b'\n';
    for byte in text.bytes() {
        match byte {
            b'\n' => {
                in_comment = false;
                if !is_operator_byte(previous) {
                    chain = 0;
                }
            }
            _ if in_comment => continue,
            b'#' => in_comment = true,
            b'(' | b'{' => round += 1,
            b')' | b'}' => round = round.saturating_sub(1),
            b'[' => square += 1,
            b']' => square = square.saturating_sub(1),
            _ if is_operator_byte(byte) => chain += 1,
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            previous = byte;
        }
        if round > MAX_BRACKET_DEPTH || square > MAX_SQUARE_DEPTH || chain > MAX_CHAIN {
            return true;
        }
    }
    let mut open = 0usize;
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        match word {
            "if" | "for" | "while" | "function" | "begin" | "let" | "try" | "module"
            | "baremodule" | "quote" | "struct" | "do" | "macro" | "where" | "return" | "const"
            | "global" | "local" => open += 1,
            "end" => open = open.saturating_sub(1),
            _ => {}
        }
        if open > MAX_OPEN_WORDS {
            return true;
        }
    }
    false
}

fn is_operator_byte(byte: u8) -> bool {
    matches!(
        byte,
        b'^' | b'?'
            | b'!'
            | b'~'
            | b'-'
            | b'+'
            | b'='
            | b'&'
            | b'|'
            | b'<'
            | b'>'
            | b':'
            | b'$'
            | b'@'
            | b'\''
            | b'\\'
            | b'/'
            | b'*'
            | b'%'
            | b'.'
    )
}

struct Converter<'a> {
    too_deep: &'a mut bool,
}

fn span(node: &SyntaxNode) -> Span {
    // The parser keeps surrounding trivia inside some nodes; report the
    // significant range.
    let significant = |token: &fatou_parser::syntax::SyntaxToken| {
        !token.text().trim().is_empty() && !matches!(token.kind(), K::COMMENT | K::BLOCK_COMMENT)
    };
    let mut tokens = node
        .descendants_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .filter(significant);
    let whole = node.text_range();
    let Some(first) = tokens.next() else {
        return usize::from(whole.start())..usize::from(whole.start());
    };
    let last = tokens.last().unwrap_or_else(|| first.clone());
    usize::from(first.text_range().start())..usize::from(last.text_range().end())
}

fn text(node: &SyntaxNode) -> String {
    node.text().to_string().trim().to_string()
}

fn has(node: &SyntaxNode, kind: K) -> bool {
    node.children_with_tokens()
        .any(|child| child.kind() == kind)
}

fn child(node: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    node.children().find(|child| child.kind() == kind)
}

/// Every significant token directly under `node`.
fn tokens(node: &SyntaxNode) -> Vec<(K, String)> {
    node.children_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .filter(|token| !token.text().trim().is_empty())
        .filter(|token| !matches!(token.kind(), K::COMMENT | K::BLOCK_COMMENT))
        .map(|token| (token.kind(), token.text().to_string()))
        .collect()
}

impl Converter<'_> {
    fn block(&mut self, node: &SyntaxNode, depth: usize) -> Ex {
        let list = node.children().map(|c| self.ex(&c, depth + 1)).collect();
        Ex::new(span(node), Kind::Block(list))
    }

    fn list(&mut self, node: &SyntaxNode, depth: usize) -> Vec<Ex> {
        node.children().map(|c| self.ex(&c, depth + 1)).collect()
    }

    fn only(&mut self, node: &SyntaxNode, depth: usize) -> Option<Ex> {
        let first = node.children().next()?;
        Some(self.ex(&first, depth + 1))
    }

    fn body(&mut self, node: &SyntaxNode, depth: usize) -> Ex {
        match child(node, K::BLOCK) {
            Some(block) => self.block(&block, depth + 1),
            None => Ex::new(span(node), Kind::Block(Vec::new())),
        }
    }

    fn ex(&mut self, node: &SyntaxNode, depth: usize) -> Ex {
        let at = span(node);
        if depth > MAX_TREE_DEPTH {
            *self.too_deep = true;
            return Ex::new(at, Kind::Other(Vec::new()));
        }
        let kind = self.kind(node, depth);
        match kind {
            // Wrappers without meaning of their own keep the inner node.
            Err(inner) => inner,
            Ok(kind) => Ex::new(at, kind),
        }
    }

    fn kind(&mut self, node: &SyntaxNode, depth: usize) -> Result<Kind, Ex> {
        Ok(match node.kind() {
            K::NAME => Kind::Name(text(node)),
            K::OPERATOR_ATOM => Kind::Name(text(node)),
            K::LITERAL => {
                let parts = tokens(node);
                let kind = match parts.last().map(|(kind, _)| *kind) {
                    Some(K::FLOAT) => Lit::Float,
                    Some(K::TRUE_KW | K::FALSE_KW) => Lit::Bool,
                    Some(K::CHAR) => Lit::Char,
                    Some(K::INTEGER | K::HEX_INT | K::BIN_INT | K::OCT_INT) => Lit::Int,
                    _ => Lit::Float,
                };
                Kind::Lit(kind, text(node))
            }
            K::STRING_LITERAL => {
                let children = self.list(node, depth);
                let raw = text(node);
                let plain = raw.trim_matches('"').to_string();
                if children.is_empty() && raw.starts_with('"') {
                    Kind::Lit(Lit::Str, plain)
                } else if let Some(prefix) = raw.split('"').next().filter(|p| !p.is_empty()) {
                    let inner = raw.get(prefix.len()..).unwrap_or("").trim_matches('"');
                    Kind::Macro(
                        format!("{prefix}_str"),
                        vec![Ex::new(span(node), Kind::Lit(Lit::Str, inner.to_string()))],
                    )
                } else {
                    Kind::Lit(Lit::Str, plain)
                }
            }
            K::QUOTE_SYM => Kind::Symbol(text(node).trim_start_matches(':').to_string()),
            K::PAREN_EXPR | K::ARG | K::CONDITION | K::SIGNATURE => {
                let count = node.children().count();
                match self.only(node, depth) {
                    Some(inner) if count == 1 => return Err(inner),
                    Some(_) => Kind::Other(self.list(node, depth)),
                    None => match tokens(node).as_slice() {
                        // `(-)`: a parenthesised operator is a name.
                        [_, (_, operator), _] => Kind::Name(operator.clone()),
                        [(_, operator)] => Kind::Name(operator.clone()),
                        _ => Kind::Tuple(Vec::new()),
                    },
                }
            }
            K::BINARY_EXPR => return self.binary(node, depth),
            K::COMPARISON_EXPR => {
                let operands = self.list(node, depth);
                let operators: Vec<String> = tokens(node).into_iter().map(|(_, t)| t).collect();
                Kind::Chain(operands, operators)
            }
            K::SPLAT_EXPR => match self.only(node, depth) {
                Some(inner) => Kind::Unary("...".to_string(), inner),
                None => Kind::Other(Vec::new()),
            },
            K::UNARY_EXPR | K::POSTFIX_EXPR => {
                let operator = tokens(node)
                    .first()
                    .map_or(String::new(), |(_, t)| t.clone());
                match self.only(node, depth) {
                    Some(inner) => match (&*inner.kind, operator.as_str()) {
                        (Kind::Lit(kind @ (Lit::Int | Lit::Float), value), "-")
                            if !value.starts_with('-') =>
                        {
                            Kind::Lit(*kind, format!("-{value}"))
                        }
                        _ => Kind::Unary(operator, inner),
                    },
                    None => Kind::Other(Vec::new()),
                }
            }
            K::TERNARY_EXPR => {
                let mut parts = self.list(node, depth).into_iter();
                match (parts.next(), parts.next(), parts.next()) {
                    (Some(cond), Some(then), other) => Kind::If(cond, then, other),
                    _ => Kind::Other(Vec::new()),
                }
            }
            K::IF_EXPR | K::ELSEIF_CLAUSE => {
                let cond = child(node, K::CONDITION).map(|c| self.ex(&c, depth + 1));
                let then = self.body(node, depth);
                let mut other = child(node, K::ELSE_CLAUSE).map(|c| self.body(&c, depth + 1));
                if node.kind() == K::IF_EXPR {
                    let clauses: Vec<_> = node
                        .children()
                        .filter(|c| c.kind() == K::ELSEIF_CLAUSE)
                        .collect();
                    for clause in clauses.iter().rev() {
                        let cond = child(clause, K::CONDITION).map(|c| self.ex(&c, depth + 1));
                        let then = self.body(clause, depth + 1);
                        if let Some(cond) = cond {
                            other = Some(Ex::new(span(clause), Kind::If(cond, then, other)));
                        }
                    }
                }
                match cond {
                    Some(cond) => Kind::If(cond, then, other),
                    None => Kind::Other(vec![then]),
                }
            }
            K::BLOCK | K::PAREN_BLOCK | K::TOPLEVEL_SEMICOLON | K::ROOT => {
                Kind::Block(self.list(node, depth))
            }
            K::BEGIN_EXPR => Kind::Block(vec![self.body(node, depth)]),
            K::LET_EXPR => {
                let mut list = child(node, K::LET_BINDINGS)
                    .map(|bindings| self.list(&bindings, depth + 1))
                    .unwrap_or_default();
                list.push(self.body(node, depth));
                Kind::Block(list)
            }
            K::TUPLE_EXPR | K::BARE_TUPLE_EXPR => Kind::Tuple(self.list(node, depth)),
            K::VECT_EXPR => Kind::Vect(self.list(node, depth)),
            K::MATRIX_EXPR => {
                let rows: Vec<_> = node
                    .children()
                    .filter(|c| c.kind() == K::MATRIX_ROW)
                    .collect();
                Kind::Matrix(
                    rows.iter()
                        .flat_map(|row| self.list(row, depth + 1))
                        .collect(),
                )
            }
            K::INDEX_EXPR => {
                let base = node.children().next().map(|c| self.ex(&c, depth + 1));
                let args = child(node, K::ARG_LIST)
                    .map(|list| self.list(&list, depth + 1))
                    .unwrap_or_default();
                match base {
                    Some(base) => Kind::Index(base, args),
                    None => Kind::Other(args),
                }
            }
            K::COMPREHENSION | K::GENERATOR => {
                let filtered = node.descendants().any(|c| c.kind() == K::COMPREHENSION_IF);
                let bindings = self.bindings(node, depth);
                let body = node
                    .children()
                    .find(|c| !matches!(c.kind(), K::FOR_BINDING | K::COMPREHENSION_IF))
                    .map(|c| self.ex(&c, depth + 1));
                match body {
                    Some(body) if !bindings.is_empty() => {
                        Kind::Comprehension(body, bindings, filtered)
                    }
                    Some(body) => Kind::Other(vec![body]),
                    None => Kind::Other(Vec::new()),
                }
            }
            K::RANGE_EXPR => Kind::Range(self.list(node, depth)),
            K::CURLY_EXPR => {
                let mut children = node.children();
                let base = children.next().map(|c| self.ex(&c, depth + 1));
                let args = child(node, K::ARG_LIST)
                    .map(|list| self.list(&list, depth + 1))
                    .unwrap_or_default();
                match base {
                    Some(base) => Kind::Curly(base, args),
                    None => Kind::Other(args),
                }
            }
            K::TYPE_ANNOTATION => {
                let mut parts = self.list(node, depth);
                match (parts.pop(), parts.pop()) {
                    (Some(ty), base) => Kind::Annot(base, ty),
                    (None, _) => Kind::Other(Vec::new()),
                }
            }
            K::JUXTAPOSE_EXPR => {
                let mut parts = self.list(node, depth);
                match (parts.pop(), parts.pop()) {
                    (Some(rhs), Some(lhs)) => Kind::Binary("*".to_string(), lhs, rhs),
                    _ => Kind::Other(parts),
                }
            }
            K::CALL_EXPR | K::DOT_CALL_EXPR => self.call(node, depth),
            K::DO_EXPR => {
                let params = child(node, K::DO_PARAMS)
                    .map(|list| self.params(&list, depth + 1).0)
                    .unwrap_or_default();
                let body = self.body(node, depth);
                let inner = node
                    .children()
                    .find(|c| matches!(c.kind(), K::CALL_EXPR | K::DOT_CALL_EXPR));
                match inner.map(|c| self.call(&c, depth + 1)) {
                    Some(Kind::Call(mut call)) => {
                        call.do_body = Some((params, body));
                        Kind::Call(call)
                    }
                    _ => Kind::Other(vec![body]),
                }
            }
            K::RETURN_EXPR => Kind::Return(self.only(node, depth)),
            K::BREAK_EXPR | K::CONTINUE_EXPR => Kind::Jump,
            K::WHILE_EXPR => {
                let cond = child(node, K::CONDITION).map(|c| self.ex(&c, depth + 1));
                let body = self.body(node, depth);
                match cond {
                    Some(cond) => Kind::While(cond, body),
                    None => Kind::Other(vec![body]),
                }
            }
            K::FOR_EXPR => {
                let bindings = self.bindings(node, depth);
                Kind::For(bindings, self.body(node, depth))
            }
            K::ASSIGNMENT_EXPR | K::KEYWORD_ARG => self.assignment(node, depth),
            K::FUNCTION_DEF => {
                let signature = child(node, K::SIGNATURE);
                let body = self.body(node, depth);
                let head = signature.and_then(|s| {
                    let inner = s.children().next()?;
                    self.head(&inner, depth + 1)
                });
                match head {
                    Some(mut def) => {
                        def.body = Some(body);
                        Kind::Def(Box::new(def))
                    }
                    None => Kind::Other(vec![body]),
                }
            }
            K::MACRO_CALL => {
                let name = child(node, K::MACRO_NAME).map_or(String::new(), |macro_name| {
                    let whole = text(&macro_name).replace('@', "");
                    whole.rsplit('.').next().unwrap_or("").to_string()
                });
                let mut args = Vec::new();
                for part in node.children().filter(|c| c.kind() != K::MACRO_NAME) {
                    if part.kind() == K::ARG_LIST {
                        for inner in part.children() {
                            if inner.kind() == K::PARAMETERS {
                                args.extend(self.list(&inner, depth + 1));
                            } else {
                                args.push(self.ex(&inner, depth + 1));
                            }
                        }
                    } else {
                        args.push(self.ex(&part, depth + 1));
                    }
                }
                Kind::Macro(name, args)
            }
            K::DOC => {
                let last = node.children().last();
                match last {
                    Some(last) if last.kind() != K::STRING_LITERAL => {
                        return Err(self.ex(&last, depth + 1));
                    }
                    _ => Kind::Other(Vec::new()),
                }
            }
            K::CONST_STMT => match self.only(node, depth) {
                Some(inner) => Kind::Const(inner),
                None => Kind::Other(Vec::new()),
            },
            K::MODULE_DEF => {
                let name = child(node, K::SIGNATURE).map_or(String::new(), |s| text(&s));
                Kind::Module(name, self.body(node, depth))
            }
            K::STRUCT_DEF | K::ABSTRACT_DEF | K::PRIMITIVE_DEF => self.type_def(node, depth),
            K::USING_STMT | K::IMPORT_STMT => self.import(node),
            K::EXPORT_STMT => Kind::Export(
                node.descendants_with_tokens()
                    .filter_map(SyntaxElement::into_token)
                    .filter(|t| !matches!(t.kind(), K::EXPORT_KW | K::COMMA | K::COMMENT))
                    .map(|t| t.text().trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect(),
            ),
            K::QUOTE_EXPR => Kind::Quote(vec![self.body(node, depth)]),
            K::INTERPOLATION => Kind::Quote(self.list(node, depth)),
            _ => Kind::Other(self.list(node, depth)),
        })
    }

    fn binary(&mut self, node: &SyntaxNode, depth: usize) -> Result<Kind, Ex> {
        let operator = tokens(node)
            .first()
            .map_or(String::new(), |(_, t)| t.clone());
        let operands = self.list(node, depth);
        if operator == "." {
            let field = node.children().nth(1).map_or(String::new(), |c| {
                text(&c)
                    .trim_start_matches(':')
                    .trim_matches(['(', ')'])
                    .to_string()
            });
            return Ok(match operands.into_iter().next() {
                Some(base) => Kind::Field(base, field),
                None => Kind::Other(Vec::new()),
            });
        }
        let mut operands = operands.into_iter();
        let (Some(first), Some(second)) = (operands.next(), operands.next()) else {
            return Ok(Kind::Other(Vec::new()));
        };
        let mut left = Ex::new(
            first.span.start..second.span.end,
            Kind::Binary(operator.clone(), first, second),
        );
        for next in operands {
            left = Ex::new(
                left.span.start..next.span.end,
                Kind::Binary(operator.clone(), left.clone(), next),
            );
        }
        Err(left)
    }

    fn call(&mut self, node: &SyntaxNode, depth: usize) -> Kind {
        let list = child(node, K::ARG_LIST);
        let callee = match node.children().next() {
            Some(first) if first.kind() != K::ARG_LIST => self.ex(&first, depth + 1),
            _ => {
                let name = tokens(node)
                    .first()
                    .map_or(String::new(), |(_, t)| t.clone());
                Ex::new(span(node), Kind::Name(name))
            }
        };
        let mut call = Call {
            callee,
            args: Vec::new(),
            keywords: Vec::new(),
            broadcast: node.kind() == K::DOT_CALL_EXPR,
            splat: false,
            do_body: None,
        };
        let mut parts: Vec<(SyntaxNode, bool)> = Vec::new();
        for part in list.iter().flat_map(SyntaxNode::children) {
            if part.kind() == K::PARAMETERS {
                parts.extend(part.children().map(|c| (c, true)));
            } else {
                parts.push((part, false));
            }
        }
        for (part, keyword) in parts {
            if part.descendants().any(|n| n.kind() == K::SPLAT_EXPR)
                && matches!(
                    part.children().next().map(|c| c.kind()),
                    Some(K::SPLAT_EXPR)
                )
            {
                call.splat = true;
            }
            let value = self.ex(&part, depth + 1);
            match &*value.kind {
                Kind::Assign(op, name, inner) if op == "=" && part.kind() == K::KEYWORD_ARG => call
                    .keywords
                    .push((name.name().map(str::to_string), inner.clone())),
                _ if keyword => call
                    .keywords
                    .push((value.name().map(str::to_string), value.clone())),
                _ => call.args.push(value),
            }
        }
        Kind::Call(Box::new(call))
    }

    fn bindings(&mut self, node: &SyntaxNode, depth: usize) -> Vec<(Ex, Ex)> {
        let mut out = Vec::new();
        let mut pending: Option<Ex> = None;
        for binding in node.children().filter(|c| c.kind() == K::FOR_BINDING) {
            for part in binding.children() {
                let value = self.ex(&part, depth + 1);
                if let (Kind::Assign(_, var, iter), None) = (&*value.kind, &pending) {
                    out.push((var.clone(), iter.clone()));
                } else if let Some(var) = pending.take() {
                    out.push((var, value));
                } else {
                    pending = Some(value);
                }
            }
        }
        out
    }

    fn assignment(&mut self, node: &SyntaxNode, depth: usize) -> Kind {
        let operator = tokens(node)
            .first()
            .map_or(String::new(), |(_, t)| t.clone());
        let mut children = node.children();
        let (Some(lhs), Some(rhs)) = (children.next(), children.next()) else {
            return Kind::Other(self.list(node, depth));
        };
        if operator == "="
            && node.kind() == K::ASSIGNMENT_EXPR
            && let Some(mut def) = self.head(&lhs, depth + 1)
        {
            def.body = Some(self.ex(&rhs, depth + 1));
            return Kind::Def(Box::new(def));
        }
        let lhs = self.ex(&lhs, depth + 1);
        Kind::Assign(operator, lhs, self.ex(&rhs, depth + 1))
    }

    /// Reads a definition head, or `None` when `node` is not one.
    fn head(&mut self, node: &SyntaxNode, depth: usize) -> Option<Def> {
        let signature = span(node);
        let mut wheres = Vec::new();
        let mut current = node.clone();
        loop {
            match current.kind() {
                K::WHERE_EXPR => {
                    let mut parts = current.children();
                    let inner = parts.next()?;
                    for bound in parts {
                        let list: Vec<SyntaxNode> = if bound.kind() == K::BRACES {
                            bound.children().collect()
                        } else {
                            vec![bound]
                        };
                        for item in list {
                            let value = self.ex(&item, depth + 1);
                            match &*value.kind {
                                Kind::Binary(op, name, upper) if op == "<:" => {
                                    if let Some(name) = name.name() {
                                        wheres.push((name.to_string(), Some(upper.clone())));
                                    }
                                }
                                Kind::Name(name) => wheres.push((name.clone(), None)),
                                _ => {}
                            }
                        }
                    }
                    current = inner;
                }
                K::TYPE_ANNOTATION | K::SIGNATURE => current = current.children().next()?,
                _ => break,
            }
        }
        let mut def = Def {
            name: None,
            qualifier: None,
            params: Vec::new(),
            keywords: Vec::new(),
            wheres,
            signature,
            body: None,
        };
        match current.kind() {
            K::CALL_EXPR => {
                let list = child(&current, K::ARG_LIST)?;
                let first = current.children().next()?;
                if first.kind() == K::ARG_LIST {
                    def.name = tokens(&current).first().map(|(_, t)| t.clone());
                } else {
                    let callee = self.ex(&first, depth + 1);
                    let base = match &*callee.kind {
                        Kind::Curly(base, _) => base.clone(),
                        _ => callee,
                    };
                    match &*base.kind {
                        Kind::Name(name) => def.name = Some(name.clone()),
                        Kind::Field(module, name) => {
                            def.name = Some(name.clone());
                            def.qualifier = Some(dotted(module)?);
                        }
                        _ => {}
                    }
                }
                (def.params, def.keywords) = self.params(&list, depth + 1);
            }
            K::BINARY_EXPR => {
                let operator = tokens(&current).first()?.1.clone();
                if operator == "." {
                    return None;
                }
                def.name = Some(operator);
                for side in current.children() {
                    def.params.push(self.param(&side, depth + 1));
                }
            }
            K::UNARY_EXPR => {
                def.name = Some(tokens(&current).first()?.1.clone());
                let inner = current.children().next()?;
                def.params.push(self.param(&inner, depth + 1));
            }
            K::NAME if node.kind() == K::SIGNATURE || node.kind() == K::NAME => return None,
            _ => return None,
        }
        Some(def)
    }

    fn params(&mut self, list: &SyntaxNode, depth: usize) -> (Vec<Param>, Vec<Param>) {
        let (mut positional, mut keywords) = (Vec::new(), Vec::new());
        for part in list.children() {
            if part.kind() == K::PARAMETERS {
                for inner in part.children() {
                    keywords.push(self.param(&inner, depth + 1));
                }
            } else {
                positional.push(self.param(&part, depth + 1));
            }
        }
        (positional, keywords)
    }

    fn param(&mut self, node: &SyntaxNode, depth: usize) -> Param {
        let vararg = matches!(node.kind(), K::SPLAT_EXPR)
            || matches!(
                node.children().next().map(|c| c.kind()),
                Some(K::SPLAT_EXPR)
            );
        let mut value = self.ex(node, depth + 1);
        if let Kind::Unary(op, inner) = &*value.kind
            && vararg
            && op == "..."
        {
            value = inner.clone();
        }
        param_of(&value, vararg)
    }

    fn type_def(&mut self, node: &SyntaxNode, depth: usize) -> Kind {
        let Some(signature) = child(node, K::SIGNATURE) else {
            return Kind::Other(Vec::new());
        };
        let head = self.ex(&signature, depth + 1);
        let (base, parent) = match &*head.kind {
            Kind::Binary(op, base, parent) if op == "<:" => (base.clone(), Some(parent.clone())),
            _ => (head, None),
        };
        let name = match &*base.kind {
            Kind::Curly(inner, _) => inner.name().unwrap_or("").to_string(),
            _ => base.name().unwrap_or("").to_string(),
        };
        if node.kind() != K::STRUCT_DEF {
            return Kind::Abstract(name, parent);
        }
        let body = self.body(node, depth);
        let mut fields = Vec::new();
        if let Kind::Block(list) = &*body.kind {
            for item in list {
                let item = match &*item.kind {
                    Kind::Const(inner) => inner,
                    _ => item,
                };
                if matches!(
                    &*item.kind,
                    Kind::Name(_) | Kind::Annot(Some(_), _) | Kind::Assign(..)
                ) {
                    fields.push(param_of(item, false));
                }
            }
        }
        Kind::Struct(name, parent, fields, body)
    }

    fn import(&mut self, node: &SyntaxNode) -> Kind {
        let using = node.kind() == K::USING_STMT;
        let selected = has(node, K::COLON);
        let mut paths: Vec<(String, Option<String>)> = Vec::new();
        for part in node.children() {
            match part.kind() {
                K::IMPORT_PATH => paths.push((text(&part), None)),
                K::IMPORT_ALIAS => {
                    let path = child(&part, K::IMPORT_PATH).map_or(String::new(), |p| text(&p));
                    let alias = tokens(&part).last().map(|(_, t)| t.clone());
                    paths.push((path, alias));
                }
                _ => {}
            }
        }
        if selected {
            let mut paths = paths.into_iter();
            let module = paths.next().map_or(String::new(), |(path, _)| path);
            let names = paths
                .map(|(name, alias)| (name.clone(), alias.unwrap_or(name)))
                .collect();
            return Kind::Import(using, module, names, None);
        }
        let mut imports = paths.into_iter().map(|(path, alias)| {
            // `import A.f` binds `f`; `import A` binds the module.
            match path.trim_start_matches('.').rsplit_once('.') {
                Some((module, name)) if !using => Kind::Import(
                    using,
                    module.to_string(),
                    vec![(name.to_string(), alias.unwrap_or_else(|| name.to_string()))],
                    None,
                ),
                _ => Kind::Import(using, path, Vec::new(), alias),
            }
        });
        match (imports.next(), imports.next()) {
            (Some(only), None) => only,
            (Some(first), Some(second)) => {
                let at = span(node);
                let list = [first, second].into_iter().chain(imports);
                Kind::Block(list.map(|kind| Ex::new(at.clone(), kind)).collect())
            }
            (None, _) => Kind::Other(Vec::new()),
        }
    }
}

fn param_of(value: &Ex, vararg: bool) -> Param {
    let mut param = Param {
        name: None,
        ty: None,
        default: None,
        vararg,
    };
    let mut target = value.clone();
    if let Kind::Assign(_, inner, default) = &*value.kind {
        param.default = Some(default.clone());
        target = inner.clone();
    }
    if let Kind::Macro(_, args) = &*target.kind
        && let [inner] = args.as_slice()
    {
        // `@nospecialize(x)` is `x` for dispatch.
        target = inner.clone();
    }
    if let Kind::Annot(base, ty) = &*target.kind {
        param.ty = Some(ty.clone());
        param.name = base.as_ref().and_then(|b| b.name().map(str::to_string));
    } else {
        param.name = target.name().map(str::to_string);
    }
    param
}

/// `A.B` as text when `ex` is a plain dotted path.
pub(super) fn dotted(ex: &Ex) -> Option<String> {
    match &*ex.kind {
        Kind::Name(name) => Some(name.clone()),
        Kind::Field(base, name) => Some(format!("{}.{name}", dotted(base)?)),
        _ => None,
    }
}

/// One-based line of a byte offset.
pub(super) fn line_of(text: &str, offset: usize) -> usize {
    1 + text
        .as_bytes()
        .iter()
        .take(offset)
        .filter(|byte| **byte == b'\n')
        .count()
}
