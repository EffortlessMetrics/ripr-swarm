//! #15277: a test receiver bound by `let s: Box<dyn Trait> = Box::new(value);`.
//!
//! Method syntax on such a receiver calls a `Trait` method through the
//! vtable of the boxed value's type, so `s.area()` runs the same body as
//! `value.area()` would for a `Trait` method. The reading is narrower than
//! the plain one on purpose:
//!
//! - only the owner's own trait may be the `dyn` trait. An inherent method
//!   of the boxed type is not callable through `dyn Trait`, and a method of
//!   another trait may resolve elsewhere;
//! - the trait must be declared exactly once in the workspace with a bare
//!   header (no generics, supertraits or `where` clause). `Box<T>` forwards
//!   std traits such as `Iterator` or `Display` when `T` implements them, and
//!   a supertrait is how `dyn Trait` would implement one, so a header with
//!   none leaves `Box` only its own methods and the blanket impls;
//! - a method name that `Box` itself or a blanket impl can answer
//!   ([`BOX_RECEIVER_METHODS`]) is refused, since method lookup tries the
//!   `Box` before the `dyn` value inside it;
//! - no workspace `impl` header or `type` item mentions `dyn` or `Box`, and
//!   `dyn Trait` (by any path) is spelled only as a `: Box<dyn Trait>`
//!   annotation ([`workspace_may_extend_dyn_or_box`]): `Box` forwards a std
//!   trait the trait object implements, and an impl on the object or the box
//!   is found before the boxed value's vtable;
//! - a `mut` binding may be reassigned to another boxed type, so it is not
//!   read;
//! - `Box` must be the std type: no workspace file declares or rebinds it;
//! - the indexed sources are the whole program and define the method only
//!   in the trait and the one impl ([`closed_dispatch`]): a blanket or other
//!   trait's `method` covering `Box`, from any source, answers the call at
//!   the `Box` autoref step, before the vtable.
//!
//! Every other gate of the plain receiver reading still applies to the
//! boxed value: its type must be one of the owner's receivers, competing
//! same-name methods refuse, and the trait must be in the test's scope.

use super::{
    OwnerPinSyntax, RustIndex, TestSummary, builtin_type_unshadowed, closed_dispatch,
    is_ident_byte, is_plain_identifier, matching_close, receiver_let_bindings, whole_word_offsets,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, ast};

/// Method names a `Box<dyn Trait>` receiver may resolve on the `Box` (its
/// inherent methods and its `Deref`, `AsRef` and `Borrow` family) or on a
/// blanket impl that covers it (`Any`, `Into`, `ToOwned`, ..), before the
/// lookup reaches the boxed value.
const BOX_RECEIVER_METHODS: &[&str] = &[
    "as_mut",
    "as_mut_ptr",
    "as_ptr",
    "as_ref",
    "borrow",
    "borrow_mut",
    "clone",
    "clone_from",
    "clone_into",
    "cmp",
    "deref",
    "deref_mut",
    "downcast",
    "eq",
    "fmt",
    "from",
    "ge",
    "gt",
    "hash",
    "into",
    "into_inner",
    "into_pin",
    "le",
    "lt",
    "ne",
    "partial_cmp",
    "to_owned",
    "to_string",
    "try_from",
    "try_into",
    "type_id",
];

/// The trait whose `Box<dyn ..>` bindings may type a receiver for a call of
/// `method`: `trait_name` when its declaration and the method name pass
/// the gates in the module docs.
pub(super) fn dyn_box_trait<'t>(
    trait_name: &'t str,
    method: &str,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<&'t str> {
    (!BOX_RECEIVER_METHODS.contains(&method) && workspace_admits(trait_name, method, index, syntax))
        .then_some(trait_name)
}

/// The relation-side reading (#15277): whether some `recv.method(..)` call
/// in the test has a receiver that every `let` binds as
/// `Box<dyn trait_name>` around a constructor of `impl_type` (`Square(3)`,
/// `Square { .. }`, or the unit value `Square`), under the same trait and
/// method-name gates as [`dyn_box_trait`]. Field and method-chain receivers
/// are not read.
pub(in crate::analysis::classify) fn boxed_receiver_calls_impl(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    trait_name: &str,
    index: &RustIndex,
) -> bool {
    if !is_plain_identifier(method) || BOX_RECEIVER_METHODS.contains(&method) {
        return false;
    }
    let masked = mask_comments_and_strings(&test.body);
    let bytes = masked.as_bytes();
    let call = format!(".{method}");
    let found = masked.match_indices(&call).any(|(dot, _)| {
        let after = dot + call.len();
        if bytes.get(after).copied().is_some_and(is_ident_byte)
            || !masked[after..].trim_start().starts_with('(')
        {
            return false;
        }
        let start = masked[..dot]
            .char_indices()
            .rev()
            .find(|&(_, character)| {
                !(crate::analysis::is_name_letter(character) || character == '_')
            })
            .map_or(0, |(at, character)| at + character.len_utf8());
        let receiver = &masked[start..dot];
        if !is_plain_identifier(receiver) || masked[..start].trim_end().ends_with(['.', ':']) {
            return false;
        }
        !binding_is_mut(&masked, receiver)
            && receiver_let_bindings(test, receiver).is_some_and(|bindings| {
                !bindings.is_empty()
                    && bindings.iter().all(|binding| {
                        dyn_box_value(binding, trait_name)
                            .is_some_and(|value| constructs(value, impl_type))
                    })
            })
    });
    found
        && workspace_admits(
            trait_name,
            method,
            index,
            &index.call_identity_memos.receiver_pin_syntax,
        )
}

/// #15752: the types a trait-object receiver may hold at the method call
/// whose name starts at byte `at` of `masked_body` (the test body, comments
/// and strings masked), for the override refusal of a trait default.
///
/// `None` when the call's receiver is not a plain local, test parameter,
/// indexed element or field that the test spells as a `dyn trait_name` object (by any path, in
/// an annotation, a cast or a generic argument): the caller's other
/// readings decide that call. Otherwise one entry per binding: the boxed
/// value's own type name for an exact immutable `let r: Box<dyn trait_name>
/// = Box::new(Value(..));`, and `None` for a binding whose boxed type this
/// cannot read (another spelling, a non-`dyn` shadow, a `mut` receiver, a
/// parameter, a `for` or closure pattern in a test that spells the
/// object, a call of a factory whose declared return spells `dyn
/// trait_name` or `impl trait_name`). The method runs on that value's
/// vtable (or the factory's hidden type), so a `None` leaves open which
/// impl answers.
///
/// When the name is bound more than once, only the `let` live at the call
/// is read, if a clean parse places it and its initializer does not read
/// the name it shadows: `let s = Circle(3); s.area();` stays a call on
/// `Circle` though a later `let s: Box<dyn Shape>` shadows it.
pub(in crate::analysis::classify) fn trait_object_receiver_types<'t>(
    test: &'t TestSummary,
    masked_body: &str,
    at: usize,
    trait_name: &str,
    index: &RustIndex,
) -> Option<Vec<Option<&'t str>>> {
    let dot = at.checked_sub(1)?;
    if masked_body.as_bytes().get(dot) != Some(&b'.') {
        return None;
    }
    let start = masked_body[..dot]
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let receiver = &masked_body[start..dot];
    // #15752 residual: an indexed (`v[0].area()`) or field (`h.s.area()`)
    // receiver in a test that spells the trait object may hold any value
    // the test boxes as `dyn trait_name`, so its type is unknown. A method
    // chain (`make().area()`) and a path stay with the caller's readings.
    let indexed = receiver.is_empty() && masked_body[..dot].trim_end().ends_with(']');
    // `0..s.area()` is a range over a plain local, not a field access.
    let field = is_plain_identifier(receiver)
        && masked_body[..start].ends_with('.')
        && !masked_body[..start].ends_with("..");
    if indexed || field {
        return spells_trait_object(&test.body, trait_name).then(|| vec![None]);
    }
    if !is_plain_identifier(receiver) || masked_body[..start].trim_end().ends_with(['.', ':']) {
        return None;
    }
    local_receiver_types(test, masked_body, receiver, at, trait_name, index)
}

/// [`trait_object_receiver_types`] for a receiver already read as the plain
/// local or parameter `receiver`, at the call whose name starts at byte
/// `at`: the method-call receiver `s` of `s.area()`, or the first argument
/// `&*s` of a trait-qualified `Shape::area(&*s)` (#15752).
pub(in crate::analysis::classify) fn local_receiver_types<'t>(
    test: &'t TestSummary,
    masked_body: &str,
    receiver: &str,
    at: usize,
    trait_name: &str,
    index: &RustIndex,
) -> Option<Vec<Option<&'t str>>> {
    local_receiver_types_at(test, masked_body, receiver, at, trait_name, index, 0)
}

fn local_receiver_types_at<'t>(
    test: &'t TestSummary,
    masked_body: &str,
    receiver: &str,
    at: usize,
    trait_name: &str,
    index: &RustIndex,
    depth: usize,
) -> Option<Vec<Option<&'t str>>> {
    // A receiver ripr cannot tie to its `let` bindings (a `for` pattern, a
    // closure or test parameter, a match arm) may hold any value the test
    // spells as a `dyn trait_name` object, so its boxed type is unknown.
    let Some(bindings) = receiver_let_bindings(test, receiver) else {
        return spells_trait_object(&test.body, trait_name).then(|| vec![None]);
    };
    if bindings.is_empty() {
        return super::parameter_annotation(test, receiver)
            .is_some_and(|annotation| spells_trait_object(&annotation, trait_name))
            .then(|| vec![None]);
    }
    let bindings =
        live_binding_at(&test.body, &bindings, receiver, at).map_or(bindings, |live| vec![live]);
    // A moved-from source is read at the move; a lone binding after it (a
    // later shadow of a parameter or pattern) does not type that value.
    if depth > 0
        && bindings.iter().any(|binding| {
            (binding.as_ptr() as usize)
                .checked_sub(test.body.as_ptr() as usize)
                .is_none_or(|start| start >= at)
        })
    {
        return Some(vec![None]);
    }
    // `let t = s;` or `let r = &b;`: the call reaches the value `s` or `b`
    // holds, so their bindings type it (a few hops at most). The source is
    // read where it is moved or borrowed, not at the call: a later
    // `let s = ..` shadows it only for code after it.
    if let [binding] = bindings.as_slice()
        && let Some((source, source_at)) =
            moved_from(binding, false).filter(|(source, _)| *source != receiver)
        && let Some(moved_at) = (binding.as_ptr() as usize)
            .checked_sub(test.body.as_ptr() as usize)
            .map(|start| start + source_at)
    {
        // A chain longer than the hop limit is unread, so its type is
        // unknown rather than left to the paths that keep credit.
        if depth >= MOVE_HOPS {
            return Some(vec![None]);
        }
        let mutable = binding_is_mut(masked_body, receiver);
        // A workspace `clone` that names its return type may return another
        // type than its receiver's, so a clone of a value this can type
        // holds an unknown type; one this cannot type is left to the
        // declared-return reading. A `clone` returning `Self` keeps it.
        let unknown_clone =
            moved_from(binding, true).is_none() && workspace_clone_changes_type(index);
        return local_receiver_types_at(
            test,
            masked_body,
            source,
            moved_at,
            trait_name,
            index,
            depth + 1,
        )
        .map(|types| {
            if unknown_clone {
                return vec![None];
            }
            types
                .into_iter()
                .map(|ty| ty.filter(|_| !mutable))
                .collect()
        });
    }
    if !bindings.iter().any(|binding| {
        spells_trait_object(binding, trait_name)
            || factory_returns_trait_value(binding, trait_name, index)
            || plain_box_value(binding).is_some()
    }) {
        return None;
    }
    let mutable = binding_is_mut(masked_body, receiver);
    Some(
        bindings
            .iter()
            .map(|binding| {
                let value = dyn_box_value(binding, trait_name)
                    .or_else(|| plain_box_value(binding))
                    .filter(|_| !mutable)?;
                let head_len = value
                    .find(|character: char| {
                        !(crate::analysis::is_name_letter(character) || character == '_')
                    })
                    .unwrap_or(value.len());
                let head = &value[..head_len];
                (is_plain_identifier(head) && constructs(value, head)).then_some(head)
            })
            .collect(),
    )
}

/// How many `let t = s;` moves or borrows a receiver is followed through.
const MOVE_HOPS: usize = 4;

/// The local a `let` binding's text after the name moves, borrows or
/// clones from, with its byte offset in `binding`: `= other`, `= &other`,
/// `= &mut other`, `= other.clone()` (repeated), `= Rc::clone(&other)`
/// (also `Arc::`), each also as the tail of a block (`= { other }`,
/// `= { ..; other }`), with no annotation. The source is read at its own
/// offset, so a `let` inside the block that it names is the live one.
/// `.clone()` is followed only when `workspace_clone` is false: a workspace method
/// named `clone` may return another type. Comments and strings are masked
/// first, so a `;` or a name inside them (`{ s // ; other }`) is not read.
fn moved_from(binding: &str, workspace_clone: bool) -> Option<(&str, usize)> {
    let masked = mask_comments_and_strings(binding);
    let (value, offset) = masked_moved_from(&masked, workspace_clone)?;
    // Masking keeps every byte offset, and the value is unmasked text.
    Some((binding.get(offset..offset + value.len())?, offset))
}

/// [`moved_from`] over the masked binding text.
fn masked_moved_from(binding: &str, workspace_clone: bool) -> Option<(&str, usize)> {
    let mut value = binding.trim_start().strip_prefix('=')?.trim();
    while let Some(inner) = value
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        // The block's value is its tail, after its last statement: a `;`
        // or a block-like statement (`{ .. }`, `if .. { .. }`) at its top.
        value = inner[last_statement_end(inner, 0, inner.len()).unwrap_or(0)..].trim();
    }
    if !workspace_clone {
        for pointer in ["Rc", "Arc", "std::rc::Rc", "std::sync::Arc"] {
            if let Some(argument) = value
                .strip_prefix(pointer)
                .and_then(|rest| rest.strip_prefix("::clone("))
                .and_then(|rest| rest.strip_suffix(')'))
            {
                value = argument.trim();
            }
        }
        while let Some(rest) = value.strip_suffix(".clone()") {
            value = rest.trim_end();
        }
    }
    let value = value.strip_prefix('&').map_or(value, |rest| {
        let rest = rest.trim_start();
        rest.strip_prefix("mut")
            .filter(|after| after.starts_with(char::is_whitespace))
            .map_or(rest, str::trim_start)
    });
    let offset = (value.as_ptr() as usize).checked_sub(binding.as_ptr() as usize)?;
    is_plain_identifier(value).then_some((value, offset))
}

/// The return type `function` declares, with a whole-word `Self` read as
/// its impl's self type (`fn clone(&self) -> Self` in `impl Clone for
/// Square` returns `Square`). A `Self` whose impl type is unknown stays.
fn self_resolved_return(function: &super::FunctionSummary) -> Option<String> {
    let returned = super::declared_return_type(&function.body)?;
    let Some(self_type) = super::super::related_tests::impl_self_type_name(&function.id.0) else {
        return Some(returned);
    };
    let masked = mask_comments_and_strings(&returned);
    let mut resolved = returned.clone();
    for offset in whole_word_offsets(&masked, "Self").into_iter().rev() {
        resolved.replace_range(offset..offset + "Self".len(), &self_type);
    }
    Some(resolved)
}

/// Whether some workspace function named `clone` declares a return type
/// other than `Self`, so a `.clone()` may yield a value of another type.
fn workspace_clone_changes_type(index: &RustIndex) -> bool {
    index.functions().iter().any(|function| {
        function.name == "clone"
            && super::declared_return_type(&function.body)
                .is_none_or(|returned| returned.trim() != "Self")
    })
}

/// #15752: the one binding of `receiver` among `bindings` (slices of
/// `body`, the text after the name in each `let`) that is live at the call
/// starting at byte `at`: the last whose statement ends before the call,
/// inside a block of a clean parse of `body` that also holds the call.
/// `None` when there is only one binding, no parse, no such binding, or
/// the live one's text reads `receiver` (`let s = s;`, `let s =
/// Box::new(s);`), which carries the shadowed value's type forward.
fn live_binding_at<'t>(
    body: &'t str,
    bindings: &[&'t str],
    receiver: &str,
    at: usize,
) -> Option<&'t str> {
    let live = live_binding_in_scope(body, bindings, at)?;
    (!reads_receiver(live, receiver)).then_some(live)
}

/// The binding among `bindings` whose `let` statement ends before byte
/// `at` of `body` and whose block still covers `at`: the last such one.
/// `None` for a lone binding or when the body does not parse.
fn live_binding_in_scope<'t>(body: &'t str, bindings: &[&'t str], at: usize) -> Option<&'t str> {
    if bindings.len() < 2 {
        return None;
    }
    let parse = parse_clean_source_file(body)?;
    let root = parse.tree().syntax().clone();
    let base = body.as_ptr() as usize;
    bindings
        .iter()
        .copied()
        .filter(|binding| {
            (binding.as_ptr() as usize)
                .checked_sub(base)
                .is_some_and(|start| {
                    start + binding.len() < at && let_scope_holds(&root, start, at)
                })
        })
        .max_by_key(|binding| binding.as_ptr() as usize)
}

/// Whether the `let` statement covering byte `start` of the parsed body
/// sits directly in a block whose span also covers byte `at`.
fn let_scope_holds(root: &ra_ap_syntax::SyntaxNode, start: usize, at: usize) -> bool {
    let Ok(start) = u32::try_from(start) else {
        return false;
    };
    let Ok(at) = u32::try_from(at) else {
        return false;
    };
    let Some(token) = root.token_at_offset(start.into()).right_biased() else {
        return false;
    };
    let Some(statement) = token.parent_ancestors().find_map(ast::LetStmt::cast) else {
        return false;
    };
    statement
        .syntax()
        .parent()
        .and_then(ast::StmtList::cast)
        .is_some_and(|list| list.syntax().text_range().contains(at.into()))
}

/// #15752: whether one `let` binding's text after the name (`= mk()`,
/// `= Shapes::make()?`, `= mk().unwrap()`, `= factory.make()`) has no
/// annotation and an initializer that ends in one call: of a plain path
/// whose last segment names an indexed function without `self`, or a
/// method call naming an indexed method, that declares a return spelling
/// `dyn trait_name` or `impl trait_name`. The value's type is then hidden behind the trait,
/// so any impl, an override included, may answer a call on it.
fn factory_returns_trait_value(binding: &str, trait_name: &str, index: &RustIndex) -> bool {
    let masked = mask_comments_and_strings(binding);
    let Some(initializer) = masked.trim_start().strip_prefix('=') else {
        return false;
    };
    let mut call = initializer.trim();
    loop {
        let before = call;
        call = call.strip_suffix('?').unwrap_or(call).trim_end();
        call = call.strip_suffix(".unwrap()").unwrap_or(call).trim_end();
        if call.ends_with(')')
            && let Some(open) = call.rfind(".expect(")
            && matching_close(call, open + ".expect".len(), b'(', b')') == Some(call.len() - 1)
        {
            call = call[..open].trim_end();
        }
        if call == before {
            break;
        }
    }
    let Some(open) = final_call_open(call) else {
        return false;
    };
    let callee = call[..open].trim_end();
    let name_start = callee
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let name = &callee[name_start..];
    if !is_plain_identifier(name) {
        return false;
    }
    // `F.make()` or `Factory::new().make()`: a method call on any receiver
    // names its method; otherwise the whole callee must be a plain path.
    let method = callee[..name_start].trim_end().ends_with('.')
        && !callee[..name_start].trim_end().ends_with("..");
    if !method
        && !callee.chars().all(|character| {
            crate::analysis::name_letter::is_settled_name_letter(character)
                || matches!(character, '_' | ':')
        })
    {
        return false;
    }
    index.functions().iter().any(|function| {
        function.name == name
            && function.item.has_self_param == method
            && super::declared_return_type(&function.body).is_some_and(|returned| {
                spells_trait_path(&returned, "dyn", trait_name)
                    || spells_trait_path(&returned, "impl", trait_name)
            })
    })
}

/// The byte offset of the `(` that opens the call ending `call` (masked),
/// when `call` ends in `)`.
fn final_call_open(call: &str) -> Option<usize> {
    let bytes = call.as_bytes();
    if bytes.last() != Some(&b')') {
        return None;
    }
    let mut depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// #15752: the value of one `let` binding's text after the name whose
/// initializer is one std smart-pointer constructor around it:
/// `Box::new(value)`, `std::boxed::Box::new(value)`, `Box::<T>::new(value)`,
/// `Rc::new(value)` or `Arc::new(value)` (also by their `std` paths),
/// optionally inside a block `{ .. }` holding only that expression. An
/// annotation, if any, must be the same pointer around `_` or the value's
/// own type (`let s: Box<Square> = ..`), and so must a turbofish. The
/// pointer derefs to the value, so a trait method call on it runs the
/// value's impl.
fn plain_box_value(binding: &str) -> Option<&str> {
    let masked = mask_comments_and_strings(binding);
    let trimmed_at = masked.len() - masked.trim_start().len();
    let (annotation, equals) = match masked[trimmed_at..].strip_prefix(':') {
        Some(rest) => {
            let equals = trimmed_at + 1 + rest.find('=')?;
            (Some(masked[trimmed_at + 1..equals].trim()), equals)
        }
        None => (None, trimmed_at),
    };
    if masked.as_bytes().get(equals) != Some(&b'=') {
        return None;
    }
    // Peel `{ expr }` blocks that hold only the expression.
    let (mut start, mut end) = (equals + 1, masked.len());
    loop {
        let inner = &masked[start..end];
        let lead = inner.len() - inner.trim_start().len();
        let tail = inner.len() - inner.trim_end().len();
        (start, end) = (start + lead, end - tail);
        if masked.as_bytes().get(start) == Some(&b'{')
            && matching_close(&masked, start, b'{', b'}') == Some(end - 1)
        {
            // The block's value is its tail, after its last statement.
            start = last_statement_end(&masked, start + 1, end - 1).unwrap_or(start + 1);
            end -= 1;
            continue;
        }
        break;
    }
    let call = &masked[start..end];
    let open = call.find('(')?;
    if matching_close(&masked, start + open, b'(', b')') != Some(end - 1) {
        return None;
    }
    let callee: String = call[..open].split_whitespace().collect();
    let (pointer, turbofish) = smart_pointer_constructor(&callee)?;
    let value = binding.get(start + open + 1..end - 1)?.trim();
    let head_len = value
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(value.len());
    let head = &value[..head_len];
    if value.is_empty() || turbofish.is_some_and(|ty| ty != head) {
        return None;
    }
    if let Some(annotation) = annotation {
        let compact: String = annotation.split_whitespace().collect();
        let argument = compact
            .strip_suffix('>')
            .and_then(|rest| rest.split_once('<'))
            .filter(|(path, _)| path.rsplit("::").next() == Some(pointer))
            .map(|(_, argument)| argument)?;
        if argument != "_" && argument != head {
            return None;
        }
    }
    Some(value)
}

/// The byte after the last `;` of `masked[from..to]` that is not nested in
/// a bracket, if any.
/// #17310: in a block body, a `}` that closes a top-level block also ends
/// a statement when another expression follows it (`{ { let s = ..; } s }`,
/// `{ .. } *s`), as Rust parses a block-like expression statement, but not
/// when the block continues (`} else {`, `}.f()`, `}?`, `} as T`).
pub(in crate::analysis::classify) fn last_statement_end(
    masked: &str,
    from: usize,
    to: usize,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut last = None;
    let window = masked.get(from..to)?;
    for (offset, byte) in window.as_bytes().iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b'}' if depth == 1 => {
                depth = 0;
                let rest = window[offset + 1..].trim_start();
                let next_word: String = rest
                    .chars()
                    .take_while(|c| crate::analysis::is_name_letter(c) || *c == '_')
                    .collect();
                // A block-like statement ends at its `}` unless the block
                // continues as an expression (`else`, `as`, `.f()`, `?`, a
                // closer or separator), so `{ .. } *s` and `{ .. } &s` start
                // a new statement like `{ .. } s` does.
                if rest
                    .chars()
                    .next()
                    .is_some_and(|c| !matches!(c, '.' | '?' | ')' | ']' | '}' | ',' | ';' | '='))
                    && next_word != "else"
                    && next_word != "as"
                {
                    last = Some(from + offset + 1);
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => last = Some(from + offset + 1),
            _ => {}
        }
    }
    last
}

/// The pointer (`Box`, `Rc` or `Arc`) a compact callee path constructs
/// with `::new`, and its turbofish argument (`Box::<Square>::new`), when
/// the path is the std constructor: bare, or through `std`/`alloc`.
fn smart_pointer_constructor(callee: &str) -> Option<(&'static str, Option<&str>)> {
    let path = callee.strip_prefix("::").unwrap_or(callee);
    let path = path.strip_suffix("::new")?;
    let (path, turbofish) = match path.strip_suffix('>') {
        Some(rest) => {
            let (path, argument) = rest.split_once("::<")?;
            (path, Some(argument))
        }
        None => (path, None),
    };
    [
        ("Box", ["Box", "std::boxed::Box", "alloc::boxed::Box"]),
        ("Rc", ["Rc", "std::rc::Rc", "alloc::rc::Rc"]),
        ("Arc", ["Arc", "std::sync::Arc", "alloc::sync::Arc"]),
    ]
    .into_iter()
    .find(|(_, spellings)| spellings.contains(&path))
    .map(|(pointer, _)| (pointer, turbofish))
}

/// #15752: whether the method call whose name starts at byte `at` of
/// `masked_body` has a receiver ripr cannot type from a `let`: an indexed
/// element (`v[0].area()`), a field (`h.s.area()`), or a plain local with
/// no readable `let` (a closure or pattern parameter).
pub(in crate::analysis::classify) fn method_receiver_is_untyped(
    test: &TestSummary,
    masked_body: &str,
    at: usize,
) -> bool {
    let Some(dot) = at.checked_sub(1) else {
        return false;
    };
    if masked_body.as_bytes().get(dot) != Some(&b'.') {
        return false;
    }
    let start = masked_body[..dot]
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let receiver = &masked_body[start..dot];
    if receiver.is_empty() {
        return masked_body[..dot].trim_end().ends_with(']');
    }
    if masked_body[..start].ends_with("..") {
        return false;
    }
    // `p.0.area()`: a tuple field.
    if receiver.bytes().all(|byte| byte.is_ascii_digit()) {
        return masked_body[..start].ends_with('.');
    }
    is_plain_identifier(receiver)
        && (masked_body[..start].ends_with('.') || receiver_is_untied(test, receiver))
}

/// #15752: the plain local a method call whose name starts at byte `at` of
/// `masked_body` is made on (`s` of `s.area()`), if it is one.
pub(in crate::analysis::classify) fn method_receiver_local(
    masked_body: &str,
    at: usize,
) -> Option<&str> {
    let dot = at.checked_sub(1)?;
    if masked_body.as_bytes().get(dot) != Some(&b'.') {
        return None;
    }
    let start = masked_body[..dot]
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let receiver = &masked_body[start..dot];
    (is_plain_identifier(receiver) && !masked_body[..start].trim_end().ends_with(['.', ':']))
        .then_some(receiver)
}

/// #15752: the declared return types of the workspace functions the `let`
/// bindings of `receiver` live at byte `at` call last (`let t = c.clone();`
/// or `let s = make();`), after `?`, `.unwrap()` and `.expect(..)`.
pub(in crate::analysis::classify) fn local_initializer_returns(
    test: &TestSummary,
    receiver: &str,
    at: usize,
    index: &RustIndex,
) -> Vec<DeclaredReturn> {
    let Some(bindings) = receiver_let_bindings(test, receiver) else {
        return Vec::new();
    };
    // A live `let s = to_circle(s);` reads the shadowed `s`, but the call
    // still runs on what `to_circle` returns. Its declared return types the
    // receiver when each names a workspace struct or enum and comes from a
    // function without generic parameters; a generic or unresolved return
    // (`fn id<T>(t: T) -> T`, even beside a `struct T`) keeps every binding.
    let bindings = match live_binding_in_scope(&test.body, &bindings, at) {
        Some(live) if !reads_receiver(live, receiver) => vec![live],
        Some(live) => {
            let returns = initializer_returns_typed(test, live, index, 0);
            if !returns.is_empty()
                && returns
                    .iter()
                    .all(|returned| !returned.generic && returns_declared_type(&returned.ty, index))
            {
                return returns;
            }
            bindings
        }
        None => bindings,
    };
    bindings
        .iter()
        .flat_map(|binding| initializer_returns_typed(test, binding, index, 0))
        .collect()
}

/// Whether the head of the declared return type `returned` (after `&`,
/// `mut` and a path) is a struct or enum some workspace file declares.
fn returns_declared_type(returned: &str, index: &RustIndex) -> bool {
    declares_type(type_head(returned), index)
}

/// The last path segment of a type spelling, after `&`, `mut` and before
/// its generic arguments: `Circle` for `&mut shapes::Circle<T>`.
fn type_head(ty: &str) -> &str {
    let ty = ty
        .trim()
        .trim_start_matches(|character: char| character == '&' || character.is_whitespace());
    let ty = ty
        .strip_prefix("mut")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(ty, str::trim_start);
    let path = ty.split('<').next().unwrap_or(ty).trim();
    path.rsplit("::").next().unwrap_or(path).trim()
}

/// Whether some workspace file declares a struct or enum named `head`.
fn declares_type(head: &str, index: &RustIndex) -> bool {
    is_plain_identifier(head)
        && index.files().values().any(|facts| {
            let masked = mask_comments_and_strings(&facts.source);
            ["struct", "enum"].iter().any(|keyword| {
                whole_word_offsets(&masked, keyword).into_iter().any(|at| {
                    masked[at + keyword.len()..]
                        .trim_start()
                        .strip_prefix(head)
                        .is_some_and(|tail| {
                            !tail.starts_with(|character: char| {
                                crate::analysis::is_name_letter(character) || character == '_'
                            })
                        })
                })
            })
        })
}

/// The workspace functions named `name` (methods when `method`), narrowed
/// to those implemented on `self_type` when that type is known and has
/// one: `Circle::new` reads `Circle`'s `new`, not `Square`'s, so its
/// `-> Self` names `Circle`. An untyped call keeps every candidate.
fn candidate_returns(
    index: &RustIndex,
    name: &str,
    method: bool,
    self_type: Option<&str>,
    modules: &[String],
    test: &TestSummary,
) -> Vec<DeclaredReturn> {
    let candidates: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| function.name == name && function.item.has_self_param == method)
        .collect();
    // #17310: a name an alias in the test's scope binds (`use shapes::Square
    // as Circle;`, `type Circle = ..`) may not be the type it spells, so it
    // narrows nothing. #17315: a path spelled before it (`modules`) is read
    // as that path.
    let own: Vec<_> = self_type
        .filter(|self_type| {
            !super::super::related_tests::path_may_be_alias(modules, self_type, test, index)
        })
        .map(|self_type| {
            candidates
                .iter()
                .copied()
                .filter(|function| {
                    super::super::related_tests::impl_self_type_name(&function.id.0).as_deref()
                        == Some(self_type)
                })
                .collect()
        })
        .unwrap_or_default();
    let chosen = if own.is_empty() { candidates } else { own };
    chosen
        .into_iter()
        .filter_map(|function| {
            let declared = super::declared_return_type(&function.body)?;
            let (caller_generic, opaque) = return_generic_kind(function, &declared, index);
            self_resolved_return(function).map(|ty| DeclaredReturn {
                ty,
                generic: declares_generics(function),
                caller_generic,
                opaque,
            })
        })
        .collect()
}

/// #17310: whether `masked` spells `alias` (not as a path segment after
/// `::`) anywhere but directly before `(`, the tuple-constructor call a
/// `type` alias cannot be.
pub(in crate::analysis::classify) fn used_outside_constructor(masked: &str, alias: &str) -> bool {
    whole_word_offsets(masked, alias).into_iter().any(|at| {
        !masked[..at].trim_end().ends_with("::")
            && !masked[at + alias.len()..].trim_start().starts_with('(')
    })
}

/// One declared return type, and whether its function or enclosing impl
/// declares generic parameters (so a return named `T` may be one of them,
/// whatever workspace type shares the name).
pub(in crate::analysis::classify) struct DeclaredReturn {
    pub(in crate::analysis::classify) ty: String,
    generic: bool,
    /// #17310: the return names a generic parameter of the function or its
    /// impl (`fn id<T>(t: T) -> T`, `impl<T> V<T> { fn get(self) -> T }`),
    /// which the call's arguments or receiver choose.
    pub(in crate::analysis::classify) caller_generic: bool,
    /// #17310: the return names a parameter of the enclosing trait
    /// (`trait Mk<T> { fn mk(&self) -> T }`) or projects an associated type
    /// (`-> Self::Out`), which an impl elsewhere chooses.
    pub(in crate::analysis::classify) opaque: bool,
}

/// `(caller_generic, opaque)` for the declared return `declared` of
/// `function`, as [`DeclaredReturn`] describes them.
fn return_generic_kind(
    function: &super::FunctionSummary,
    declared: &str,
    index: &RustIndex,
) -> (bool, bool) {
    let masked_return = mask_comments_and_strings(declared);
    let mentions = |names: &[String]| {
        names
            .iter()
            .any(|name| !whole_word_offsets(&masked_return, name).is_empty())
    };
    let masked = mask_comments_and_strings(&function.body);
    let fn_params = whole_word_offsets(&masked, "fn")
        .into_iter()
        .find_map(|at| {
            let rest = masked[at + "fn".len()..].trim_start();
            rest.strip_prefix(function.name.as_str())
                .map(str::trim_start)
        })
        .map(generic_parameter_names)
        .unwrap_or_default();
    let id = &function.id.0;
    let impl_params: Vec<String> = id
        .find("::impl ")
        .zip(id.rfind("::"))
        .filter(|(start, end)| end > start)
        .map(|(start, end)| angle_bracket_identifiers(&id[start..end]))
        .unwrap_or_default();
    let trait_params = match &function.item.container {
        super::FunctionContainer::Trait { trait_name } => {
            trait_parameter_names(function, trait_name, index)
        }
        _ => Vec::new(),
    };
    // A projection by tokens, whatever the spacing (`Self::Out`,
    // `Self :: Out`, `<T as Tr>::Out`).
    let compact: String = masked_return.split_whitespace().collect();
    let projects =
        compact.contains("Self::") || masked_return.split_whitespace().any(|token| token == "as");
    (
        mentions(&fn_params) || mentions(&impl_params),
        mentions(&trait_params) || projects,
    )
}

/// The parameter names of a generic list at the start of `text`
/// (`<T: Default, 'a, const N: usize>` gives `T` and `N`), or none.
fn generic_parameter_names(text: &str) -> Vec<String> {
    let Some(rest) = text.strip_prefix('<') else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let bytes = rest.as_bytes();
    let mut take = |piece: &str| {
        let piece = piece.trim();
        let piece = piece.strip_prefix("const ").map_or(piece, str::trim_start);
        if piece.starts_with('\'') {
            return;
        }
        let name: String = piece
            .chars()
            .take_while(|c| crate::analysis::is_name_letter(c) || *c == '_')
            .collect();
        if !name.is_empty() {
            names.push(name);
        }
    };
    for (offset, &byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if offset > 0 && bytes[offset - 1] == b'-' => {}
            b')' | b']' => depth = depth.saturating_sub(1),
            b'>' if depth == 0 => {
                take(&rest[start..offset]);
                return names;
            }
            b'>' => depth -= 1,
            b',' if depth == 0 => {
                take(&rest[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    names
}

/// Every identifier inside angle brackets in an impl id segment
/// (`impl Mk<T> for V<T, Circle>` gives `T`, `T`, `Circle`): an impl's
/// parameters appear there, and the id does not keep the `impl<..>` list.
fn angle_bracket_identifiers(segment: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for character in segment.chars() {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > 0 && (crate::analysis::is_name_letter(character) || character == '_') {
            current.push(character);
        } else if !current.is_empty() {
            names.push(std::mem::take(&mut current));
        }
    }
    names
}

/// The generic parameter names of the trait `trait_name` as its file
/// declares it (`trait Mk<T: Default>` gives `T`). A trait this cannot find
/// gives none.
fn trait_parameter_names(
    function: &super::FunctionSummary,
    trait_name: &str,
    index: &RustIndex,
) -> Vec<String> {
    let last = trait_name.rsplit("::").next().unwrap_or(trait_name);
    let last = last.split('<').next().unwrap_or(last).trim();
    let Some(facts) = index.files().get(&function.file) else {
        return Vec::new();
    };
    let masked = mask_comments_and_strings(&facts.source);
    whole_word_offsets(&masked, "trait")
        .into_iter()
        .find_map(|at| {
            let rest = masked[at + "trait".len()..].trim_start();
            rest.strip_prefix(last)
                .filter(|tail| {
                    !tail.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
                })
                .map(|tail| generic_parameter_names(tail.trim_start()))
        })
        .unwrap_or_default()
}

/// Whether `function` declares generic parameters: `fn id<T>(..)`, or an
/// impl whose header carries arguments (`impl<T> Conv for Holder<T>`; an
/// impl parameter must appear in the trait or self type).
fn declares_generics(function: &super::FunctionSummary) -> bool {
    let id = &function.id.0;
    let impl_generic = id.find("::impl ").is_some_and(|start| {
        id.rfind("::")
            .filter(|end| *end > start)
            .is_some_and(|end| id[start..end].contains('<'))
    });
    let masked = mask_comments_and_strings(&function.body);
    let fn_generic = whole_word_offsets(&masked, "fn")
        .into_iter()
        .find_map(|at| {
            let rest = masked[at + "fn".len()..].trim_start();
            rest.strip_prefix(function.name.as_str())
                .map(|tail| tail.trim_start().starts_with('<'))
        })
        .unwrap_or(true);
    impl_generic || fn_generic
}

/// Depth limit for typing a local through the locals it is built from.
const LOCAL_TYPE_HOPS: usize = 4;

/// #15752: the workspace struct or enum a plain local `local` holds at
/// byte `at` of the test body, when its live `let` settles it: an
/// annotation (`let c: Circle = ..`), a constructor (`Circle(3)`,
/// `Circle { .. }`, unit `Circle`) or a call whose declared returns all
/// name one such type (`Circle::new(3)`, `make()`). `None` otherwise.
fn local_concrete_type(
    test: &TestSummary,
    local: &str,
    at: usize,
    index: &RustIndex,
    depth: usize,
) -> Option<String> {
    if depth > LOCAL_TYPE_HOPS || !is_plain_identifier(local) {
        return None;
    }
    let bindings = receiver_let_bindings(test, local)?;
    let base = test.body.as_ptr() as usize;
    let before_call = |binding: &&str| {
        (binding.as_ptr() as usize)
            .checked_sub(base)
            .is_some_and(|start| start + binding.len() < at)
    };
    let binding = match bindings.as_slice() {
        [only] => Some(*only).filter(before_call)?,
        _ => live_binding_in_scope(&test.body, &bindings, at)?,
    };
    let masked = mask_comments_and_strings(binding);
    let text = masked.trim_start();
    if let Some(annotation) = text.strip_prefix(':') {
        let ty = annotation.split('=').next().unwrap_or(annotation).trim();
        let head = type_head(ty);
        return (!ty.contains('<') && declares_type(head, index)).then(|| head.to_owned());
    }
    let initializer = text
        .strip_prefix('=')?
        .trim()
        .trim_end_matches(';')
        .trim_end();
    let constructor = initializer
        .find(['(', '{'])
        .map_or(initializer, |open| initializer[..open].trim_end());
    let closes_at_end = match initializer.find(['(', '{']) {
        None => true,
        Some(open) => {
            let (opening, closing) = if initializer.as_bytes().get(open) == Some(&b'(') {
                (b'(', b')')
            } else {
                (b'{', b'}')
            };
            matching_close(initializer, open, opening, closing) == Some(initializer.len() - 1)
        }
    };
    let head = constructor
        .rsplit("::")
        .next()
        .unwrap_or(constructor)
        .trim();
    if closes_at_end
        && constructor.chars().all(|character| {
            crate::analysis::name_letter::is_settled_name_letter(character)
                || matches!(character, '_' | ':')
        })
        && declares_type(head, index)
    {
        return Some(head.to_owned());
    }
    let returns = initializer_returns_typed(test, binding, index, depth + 1);
    let mut heads = returns.iter().map(|returned| type_head(&returned.ty));
    let first = heads.next()?;
    (heads.all(|head| head == first)
        && !returns
            .iter()
            .any(|returned| returned.generic || returned.ty.contains('<'))
        && declares_type(first, index))
    .then(|| first.to_owned())
}

/// Whether `binding` (the text after a `let` name) mentions `receiver`
/// outside comments and strings.
fn reads_receiver(binding: &str, receiver: &str) -> bool {
    !whole_word_offsets(&mask_comments_and_strings(binding), receiver).is_empty()
}

/// The declared returns (with how generic each is) of the workspace
/// functions named by the final call of one `let` binding's initializer (a
/// slice of `test.body`):
/// methods for `x.m(..)`, free functions for a plain path `m(..)`. A
/// type-qualified path (`Circle::new`) or a typed local receiver (`c` in
/// `c.clone()`) narrows the candidates to that type's own functions.
fn initializer_returns_typed(
    test: &TestSummary,
    binding: &str,
    index: &RustIndex,
    depth: usize,
) -> Vec<DeclaredReturn> {
    let masked = mask_comments_and_strings(binding);
    let Some(initializer) = masked.trim_start().strip_prefix('=') else {
        return Vec::new();
    };
    let mut call = initializer.trim();
    loop {
        let before = call;
        call = call.strip_suffix('?').unwrap_or(call).trim_end();
        call = call.strip_suffix(".unwrap()").unwrap_or(call).trim_end();
        if call.ends_with(')')
            && let Some(open) = call.rfind(".expect(")
            && matching_close(call, open + ".expect".len(), b'(', b')') == Some(call.len() - 1)
        {
            call = call[..open].trim_end();
        }
        if call == before {
            break;
        }
    }
    let Some(open) = final_call_open(call) else {
        return Vec::new();
    };
    let spelled = call[..open].trim_end();
    // #17315: a path call spelled with spaces around `::` (`shapes :: al ::
    // Circle::new`) or a bare qualified self type (`<shapes::al::Circle>::new`)
    // names the same function as its compact path.
    let compact = compact_path_callee(spelled);
    let callee = compact.as_deref().unwrap_or(spelled);
    let name_start = callee
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let name = &callee[name_start..];
    let method = callee[..name_start].trim_end().ends_with('.')
        && !callee[..name_start].trim_end().ends_with("..");
    if !is_plain_identifier(name)
        || (!method
            && !callee.chars().all(|character| {
                crate::analysis::name_letter::is_settled_name_letter(character)
                    || matches!(character, '_' | ':')
            }))
    {
        return Vec::new();
    }
    let qualifier = callee[..name_start].trim_end();
    let mut modules: Vec<String> = Vec::new();
    let self_type = if method {
        let at = (binding.as_ptr() as usize).saturating_sub(test.body.as_ptr() as usize);
        local_concrete_type(
            test,
            qualifier.trim_end_matches('.').trim_end(),
            at,
            index,
            depth,
        )
    } else {
        let mut path: Vec<String> = qualifier
            .strip_suffix("::")
            .map(|path| path.split("::").map(str::to_owned).collect())
            .unwrap_or_default();
        let ty = path
            .pop()
            .filter(|ty| ty != "Self" && is_plain_identifier(ty));
        modules = path;
        ty
    };
    candidate_returns(index, name, method, self_type.as_deref(), &modules, test)
}

/// #17315: `callee` as a compact path, when it is a path spelled with
/// whitespace around `::` or whose first segment is a bare type in angle
/// brackets (`<shapes::al::Circle>::new` reads `shapes::al::Circle::new`).
/// `None` for any other spelling, including a qualified self type with a
/// trait (`<T as Tr>::f`) or generic arguments, which name another impl or a
/// specialisation.
fn compact_path_callee(callee: &str) -> Option<String> {
    let callee = callee.trim();
    let path = if callee.starts_with('<') {
        let close = matching_close(callee, 0, b'<', b'>')?;
        let inner = &callee[1..close];
        if inner.contains(['<', '>']) || inner.split_whitespace().any(|word| word == "as") {
            return None;
        }
        format!("{}{}", inner.trim(), &callee[close + 1..])
    } else {
        callee.to_owned()
    };
    let compact = path
        .split("::")
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("::");
    // A leading `::` roots the path at an extern crate.
    let named = compact.strip_prefix("::").unwrap_or(&compact);
    (compact != callee && named.split("::").all(is_plain_identifier) && !named.is_empty())
        .then_some(compact)
}

/// #15752: the declared return types of the workspace methods a method-call
/// receiver may call: for `h.get().area()` with the call name at byte `at`
/// of `masked_body`, every indexed method named `get` taking `self`.
pub(in crate::analysis::classify) fn method_call_receiver_returns(
    test: &TestSummary,
    masked_body: &str,
    at: usize,
    index: &RustIndex,
) -> Vec<DeclaredReturn> {
    let Some(dot) = at.checked_sub(1) else {
        return Vec::new();
    };
    if masked_body.as_bytes().get(dot) != Some(&b'.') {
        return Vec::new();
    }
    let receiver = masked_body[..dot].trim_end();
    let Some(open) = final_call_open(receiver) else {
        return Vec::new();
    };
    let callee = receiver[..open].trim_end();
    let name_start = callee
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let name = &callee[name_start..];
    let before = callee[..name_start].trim_end();
    if !is_plain_identifier(name) {
        return Vec::new();
    }
    // #17315: a type-qualified call (`shapes::al::Circle::new(3).area()`)
    // returns what that type's function, or every function of that name
    // when the path may be an alias, declares.
    if before.ends_with("::") {
        let Some(mut path) = path_qualifier_before(callee, name_start) else {
            return Vec::new();
        };
        let Some(self_type) = path.pop().filter(|ty| ty != "Self") else {
            return Vec::new();
        };
        return candidate_returns(index, name, false, Some(&self_type), &path, test);
    }
    if !before.ends_with('.') || before.ends_with("..") {
        return Vec::new();
    }
    // `c.dup().area()` with `c` a local ripr can type reads that type's
    // own `dup`; any other receiver keeps every method named `dup`.
    let inner = before.trim_end_matches('.').trim_end();
    let inner_start = inner
        .char_indices()
        .rev()
        .find(|&(_, character)| !(crate::analysis::is_name_letter(character) || character == '_'))
        .map_or(0, |(offset, character)| offset + character.len_utf8());
    let self_type = (inner_start == 0
        || !inner[..inner_start].trim_end().ends_with(['.', ':', ')']))
    .then(|| local_concrete_type(test, &inner[inner_start..], at, index, 0))
    .flatten();
    candidate_returns(index, name, true, self_type.as_deref(), &[], test)
}

/// #17315: the path segments a type-qualified call spells before the name
/// starting at byte `name_start` of `text`, outermost first and ending in
/// the type: `shapes::al::Circle` for `shapes :: al :: Circle::new` or
/// `<shapes::al::Circle>::new`, with an empty first segment for a leading
/// `::`. `None` when a segment is not a plain identifier, or for a turbofish (`Vec::<u8>::new`) or a qualified self
/// type with a trait (`<T as Tr>::f`).
fn path_qualifier_before(text: &str, name_start: usize) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    let mut rest = text[..name_start].trim_end();
    while let Some(before) = rest.strip_suffix("::") {
        let before = before.trim_end();
        if let Some(inner_end) = before.strip_suffix('>') {
            let open = inner_end.rfind('<')?;
            let inner = &inner_end[open + 1..];
            if inner.split_whitespace().any(|word| word == "as")
                || inner_end[..open].trim_end().ends_with("::")
            {
                return None;
            }
            for segment in inner.rsplit("::") {
                let segment = segment.trim();
                if !is_plain_identifier(segment) {
                    return None;
                }
                segments.push(segment.to_owned());
            }
            break;
        }
        let start = before
            .char_indices()
            .rev()
            .find(|&(_, character)| {
                !(crate::analysis::is_name_letter(character) || character == '_')
            })
            .map_or(0, |(offset, character)| offset + character.len_utf8());
        let segment = &before[start..];
        // A leading `::` (`::shapes::Circle::new`) roots the path at an
        // extern crate; it is kept as an empty first segment.
        if segment.is_empty() && !segments.is_empty() {
            segments.push(String::new());
            break;
        }
        if !is_plain_identifier(segment) {
            return None;
        }
        segments.push(segment.to_owned());
        rest = before[..start].trim_end();
    }
    segments.reverse();
    (!segments.is_empty()).then_some(segments)
}

/// #15752: whether `receiver` is a local with no `let` binding in `test`
/// that ripr can read: a closure, `for` or match pattern, or a parameter.
/// A name that the test body spells only where a value is read (`Fast` in
/// `Fast.advance()` or `Counter::advance(&Fast)`) binds nothing in the test,
/// so it resolves to an item in scope (a unit struct, `const` or `static`)
/// whose type other readings settle. Any other spelling (`|S|`, `S:`,
/// `Some(S)`, `for S in`, a macro argument) may bind it, whatever its case
/// and whatever a same-named item elsewhere declares.
pub(in crate::analysis::classify) fn receiver_is_untied(
    test: &TestSummary,
    receiver: &str,
) -> bool {
    receiver_let_bindings(test, receiver).is_none_or(|bindings| bindings.is_empty())
        && !only_read_as_a_value(&mask_comments_and_strings(&test.body), &test.body, receiver)
}

/// Whether every whole-word spelling of `name` in `masked` is a method or
/// field receiver (`name.f`) or the argument of a function or method path
/// call (`Trait::f(&name)`, `Trait::f(name, ..)`). Patterns cannot hold such
/// a call, and a tuple-struct or variant pattern (`Some(&name)`) names a
/// capitalized path, so none of these spellings binds `name`.
/// `masked` is `original` with comments and strings blanked; masking keeps
/// byte offsets, so a pattern check parses `original` at the same offset.
fn only_read_as_a_value(masked: &str, original: &str, name: &str) -> bool {
    let offsets = whole_word_offsets(masked, name);
    !offsets.is_empty()
        && offsets.into_iter().all(|offset| {
            let after = masked[offset + name.len()..].trim_start();
            if after.starts_with('.') && !after.starts_with("..") {
                return true;
            }
            if !after.starts_with([')', ',']) {
                return false;
            }
            let before = masked[..offset].trim_end();
            let before = before.strip_suffix('&').map_or(before, str::trim_end);
            let Some(callee) = before.strip_suffix('(') else {
                return false;
            };
            let segment_start = callee
                .char_indices()
                .rev()
                .find(|&(_, character)| {
                    !(crate::analysis::is_name_letter(character) || character == '_')
                })
                .map_or(0, |(position, character)| position + character.len_utf8());
            let segment = &callee[segment_start..];
            segment.starts_with(crate::analysis::starts_value_name)
                && callee[..segment_start].ends_with("::")
                && !in_pattern(original, offset)
        })
}

/// #17310: whether byte `offset` of the test text sits in a pattern
/// (`if let W::v(S) = w`, a match arm, a `let` pattern) rather than in an
/// expression, where `W::v(S)` would be a call taking the value `S`. A text
/// that does not parse counts as a pattern: that spelling then binds.
fn in_pattern(text: &str, offset: usize) -> bool {
    const WRAPPER: &str = "fn ripr_pattern_scope() {\n";
    let (parse, base) = match parse_clean_source_file(text) {
        Some(parse)
            if parse
                .tree()
                .syntax()
                .descendants()
                .any(|node| ast::Fn::can_cast(node.kind())) =>
        {
            (parse, 0)
        }
        _ => {
            let Some(parse) = parse_clean_source_file(&format!("{WRAPPER}{text}\n}}")) else {
                return true;
            };
            (parse, WRAPPER.len())
        }
    };
    let Ok(at) = u32::try_from(offset + base) else {
        return true;
    };
    let Some(token) = parse
        .tree()
        .syntax()
        .token_at_offset(at.into())
        .right_biased()
    else {
        return true;
    };
    token
        .parent_ancestors()
        .take_while(|node| !ast::Expr::can_cast(node.kind()) || ast::Pat::can_cast(node.kind()))
        .any(|node| ast::Pat::can_cast(node.kind()))
}

/// Whether the masked body of `test` names any of `types` as a whole word.
pub(in crate::analysis::classify) fn names_any_type(test: &TestSummary, types: &[String]) -> bool {
    text_names_any_type(&test.body, types)
}

/// Whether masked `text` names any of `types` as a whole word.
pub(in crate::analysis::classify) fn text_names_any_type(text: &str, types: &[String]) -> bool {
    let masked = mask_comments_and_strings(text);
    types
        .iter()
        .any(|ty| !whole_word_offsets(&masked, ty).is_empty())
}

/// #15752: the types an indexed element (`v[0]`, `&*v[0]`) may hold in a
/// test that spells `dyn trait_name`: one unknown entry, as for a method
/// call on `v[0]`.
pub(in crate::analysis::classify) fn element_receiver_types<'t>(
    test: &TestSummary,
    trait_name: &str,
) -> Option<Vec<Option<&'t str>>> {
    spells_trait_object(&test.body, trait_name).then(|| vec![None])
}

/// Whether `text` (masked) spells `dyn` followed by a path whose last
/// segment is `trait_name`.
fn spells_trait_object(text: &str, trait_name: &str) -> bool {
    spells_trait_path(text, "dyn", trait_name)
}

/// Whether `text` (masked) spells `keyword` followed by a path whose last
/// segment is `trait_name`.
fn spells_trait_path(text: &str, keyword: &str, trait_name: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    whole_word_offsets(&masked, keyword)
        .into_iter()
        .any(|offset| {
            let after = masked[offset + keyword.len()..].trim_start();
            let path_len = after
                .find(|character: char| {
                    !(crate::analysis::is_name_letter(character) || matches!(character, '_' | ':'))
                })
                .unwrap_or(after.len());
            after[..path_len].rsplit("::").next() == Some(trait_name)
        })
}

/// The workspace-wide gates for `trait_name` and `method`, memoized per run
/// in `syntax`: the indexed sources are the whole program
/// ([`closed_dispatch::sources_closed`], once per run), the method is
/// defined only by the trait and at most one impl of it, one bare
/// declaration, nothing that extends the trait object or the box, and the
/// std `Box`.
fn workspace_admits(
    trait_name: &str,
    method: &str,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let key = (trait_name.to_string(), method.to_string());
    if let Some(known) = syntax.dyn_box_traits.borrow().get(&key) {
        return *known;
    }
    let admits = closed_dispatch::sources_closed(index, syntax)
        && closed_dispatch::method_defined_only_by_trait(trait_name, method, index)
        && trait_declared_once_bare(trait_name, index)
        && !workspace_may_extend_dyn_or_box(trait_name, index)
        && builtin_type_unshadowed("Box", index, syntax);
    syntax.dyn_box_traits.borrow_mut().insert(key, admits);
    admits
}

/// Whether the masked test body spells `mut receiver` anywhere (`let mut s`,
/// `&mut s`), so the boxed value may be replaced after its `let`.
pub(super) fn binding_is_mut(masked_body: &str, receiver: &str) -> bool {
    whole_word_offsets(masked_body, receiver)
        .into_iter()
        .any(|offset| masked_body[..offset].trim_end().ends_with("mut"))
}

/// Whether the workspace may give `Box<dyn trait_name>` a method the boxed
/// value's vtable does not answer, or spell the trait object in a way this
/// reading does not follow:
///
/// - an `impl` header mentions `Box` or `dyn` at all (`impl Iterator for dyn
///   crate::Shape`, `impl dyn Shape { .. }`, `impl<T> X for Box<T>`);
/// - a `type` item mentions `Box` or `dyn` (`type DynShape = dyn Shape;`
///   then `impl Iterator for DynShape`);
/// - an `impl` self type or a `type` alias's value names `trait_name` itself,
///   which before edition 2021 is the trait object (`impl Iterator for
///   Shape`, `impl Shape { .. }`), or the trait is renamed anywhere
///   (`use crate::Shape as Sh;`), which hides that spelling;
/// - `dyn <path>::trait_name` or `dyn trait_name` is spelled anywhere except
///   as a `: Box<dyn trait_name>` annotation (a macro argument such as
///   `exact!(dyn Shape)`, an `as` cast, a generic argument).
fn workspace_may_extend_dyn_or_box(trait_name: &str, index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        // A bare (edition 2018) object impl or a rename spells only the
        // trait's name, so a file naming none of the three is skipped.
        if !facts.source.contains("Box")
            && !facts.source.contains("dyn")
            && !facts.source.contains(trait_name)
        {
            return false;
        }
        let masked = mask_comments_and_strings(&facts.source);
        let mentions = |text: &str| {
            !whole_word_offsets(text, "Box").is_empty()
                || !whole_word_offsets(text, "dyn").is_empty()
        };
        let item_mentions = |keyword: &str, ends: &[char]| {
            whole_word_offsets(&masked, keyword)
                .into_iter()
                .any(|offset| {
                    let rest = &masked[offset + keyword.len()..];
                    mentions(&rest[..rest.find(ends).unwrap_or(rest.len())])
                })
        };
        // Before edition 2021 a bare trait name in type position is the
        // trait object: `impl Iterator for Shape` and `type S = Shape;`
        // extend `dyn Shape` without spelling `dyn`.
        let bare_object = whole_word_offsets(&masked, "impl")
            .into_iter()
            .any(|offset| {
                let rest = &masked[offset + "impl".len()..];
                let header = &rest[..rest.find(['{', ';']).unwrap_or(rest.len())];
                // Only the implemented-trait position (`Shape for ..`) may
                // name the trait; a self type, a bound or a `where` clause
                // (which may hold its own `for<'a>`) refuses.
                whole_word_offsets(header, trait_name)
                    .into_iter()
                    .any(|at| {
                        let after = header[at + trait_name.len()..].trim_start();
                        !after.strip_prefix("for").is_some_and(|rest| {
                            rest.starts_with(char::is_whitespace)
                                && !rest.trim_start().starts_with('<')
                        })
                    })
            })
            || whole_word_offsets(&masked, "type")
                .into_iter()
                .any(|offset| {
                    let rest = &masked[offset + "type".len()..];
                    let item = &rest[..rest.find([';', '{']).unwrap_or(rest.len())];
                    item.split_once('=')
                        .is_some_and(|(_, value)| !whole_word_offsets(value, trait_name).is_empty())
                });
        // `use crate::Shape as Sh;` gives the trait object a name the checks
        // above never read (`impl Iterator for Sh` before edition 2021).
        let renamed = whole_word_offsets(&masked, trait_name)
            .into_iter()
            .any(|at| {
                let after = masked[at + trait_name.len()..].trim_start();
                after.strip_prefix("as").is_some_and(|rest| {
                    !rest.starts_with(|character: char| {
                        crate::analysis::is_name_letter(character) || character == '_'
                    })
                })
            });
        bare_object
            || renamed
            || item_mentions("impl", &['{', ';'])
            || item_mentions("type", &[';', '{'])
            || whole_word_offsets(&masked, "dyn")
                .into_iter()
                .any(|offset| names_trait_outside_annotation(&masked, offset, trait_name))
    })
}

/// Whether the `dyn` at byte `offset` of `masked` is followed by a path whose
/// last segment is `trait_name`, in any position other than
/// `: Box<dyn trait_name>`.
fn names_trait_outside_annotation(masked: &str, offset: usize, trait_name: &str) -> bool {
    let after = masked[offset + "dyn".len()..].trim_start();
    let path_len = after
        .find(|character: char| {
            !(crate::analysis::is_name_letter(character) || matches!(character, '_' | ':'))
        })
        .unwrap_or(after.len());
    let path = &after[..path_len];
    if path.rsplit("::").next() != Some(trait_name) {
        return false;
    }
    let annotation = path == trait_name
        && masked[..offset]
            .trim_end()
            .strip_suffix('<')
            .map(str::trim_end)
            .and_then(|before| before.strip_suffix("Box"))
            .map(str::trim_end)
            .is_some_and(|before| before.ends_with(':') && !before.ends_with("::"));
    !annotation
}

/// Whether `value` is exactly `impl_type`, `impl_type(..)` or
/// `impl_type { .. }`, with nothing after it.
fn constructs(value: &str, impl_type: &str) -> bool {
    let masked = mask_comments_and_strings(value);
    let Some(rest) = masked.strip_prefix(impl_type) else {
        return false;
    };
    let rest_at = impl_type.len();
    if rest.is_empty() {
        return true;
    }
    if rest.as_bytes().first().copied().is_some_and(is_ident_byte) {
        return false;
    }
    let open_at = rest_at + (rest.len() - rest.trim_start().len());
    let (open, close) = match masked.as_bytes().get(open_at) {
        Some(b'(') => (b'(', b')'),
        Some(b'{') => (b'{', b'}'),
        _ => return false,
    };
    matching_close(&masked, open_at, open, close)
        .is_some_and(|closing| masked[closing + 1..].trim().is_empty())
}

/// The boxed value of one `let` binding's text after the name
/// (`: Box<dyn Trait> = Box::new(value)`), when the annotation is exactly
/// `Box<dyn trait_name>` and the initializer is exactly one `Box::new(..)`
/// call. `None` for any other spelling.
pub(super) fn dyn_box_value<'b>(binding: &'b str, trait_name: &str) -> Option<&'b str> {
    let masked = mask_comments_and_strings(binding);
    let colon = masked.find(':')?;
    if !masked[..colon].trim().is_empty() {
        return None;
    }
    let equals = colon + masked[colon..].find('=')?;
    let annotation: Vec<&str> = masked[colon + 1..equals]
        .split(|character: char| character.is_whitespace() || matches!(character, '<' | '>'))
        .filter(|part| !part.is_empty())
        .collect();
    let compact: String = masked[colon + 1..equals].split_whitespace().collect();
    if annotation != ["Box", "dyn", trait_name] || compact != format!("Box<dyn{trait_name}>") {
        return None;
    }
    let initializer = &masked[equals + 1..];
    let call = initializer.trim_start();
    let call_at = equals + 1 + (initializer.len() - call.len());
    let after_new = call.strip_prefix("Box::new")?;
    let open = call_at + "Box::new".len() + (after_new.len() - after_new.trim_start().len());
    let close = matching_close(&masked, open, b'(', b')')?;
    if !masked[close + 1..].trim().is_empty() {
        return None;
    }
    let value = binding.get(open + 1..close)?.trim();
    (!value.is_empty()).then_some(value)
}

/// Whether exactly one `trait trait_name` is declared across the workspace,
/// and its header is bare: nothing between the name and the `{`.
fn trait_declared_once_bare(trait_name: &str, index: &RustIndex) -> bool {
    let mut headers = index.files().values().flat_map(|facts| {
        if !facts.source.contains(trait_name) {
            return Vec::new();
        }
        let masked = mask_comments_and_strings(&facts.source);
        whole_word_offsets(&masked, "trait")
            .into_iter()
            .filter_map(|offset| {
                let after = masked[offset + "trait".len()..].trim_start();
                let rest = after.strip_prefix(trait_name)?;
                if rest.starts_with(|character: char| {
                    crate::analysis::is_name_letter(character) || character == '_'
                }) {
                    return None;
                }
                Some(
                    rest.split('{')
                        .next()
                        .is_some_and(|header| header.trim().is_empty())
                        && rest.contains('{'),
                )
            })
            .collect()
    });
    matches!((headers.next(), headers.next()), (Some(true), None))
}

#[cfg(test)]
mod tests;
