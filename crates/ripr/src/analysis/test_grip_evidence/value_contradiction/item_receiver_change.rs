//! #20378: whether a call on a `const` or `static` receiver tells the two
//! versions of the changed owner apart.
//!
//! `STEP.next(4)` runs the owner on the value the item `STEP` holds. When the
//! fold reads both versions, it can say whether they differ at that value:
//! `d + self.by` and `d - self.by` agree where `by` is 0. The pin keeps its
//! credit only where they are read and differ. A value the fold does not read
//! (a builder chain, a field set from another constant) leaves the answer
//! open, and an open answer earns nothing here: unlike a value the test
//! spells, the item's value is out of the reader's sight.

use super::owner_fold::{OwnerFold, receiver_call};
use super::{
    PointerReturnChange, ReceiverConstructors, constructor_payload_function,
    invisible_call_arguments,
};
use crate::analysis::classify::contains_as_whole_word;

impl PointerReturnChange {
    /// Whether `receiver.name(..)`, with `receiver` holding `value`, may be
    /// credited: both versions are read there and differ, or neither version's
    /// body names `self`, which leaves the call to the pin's other gates.
    /// `call` is the call as the test writes it; `value` is the item's
    /// initializer, or `None` when the receiver may hold something else.
    pub(in crate::analysis) fn separates_at_item_receiver(
        &self,
        call: &str,
        name: &str,
        self_type: &str,
        value: Option<&str>,
        constructors: Option<&ReceiverConstructors>,
    ) -> bool {
        let baseline = self.current.replacen(&self.after, &self.before, 1);
        // A constructor both versions wrap the changed payload in decides
        // nothing about which payload it holds.
        let (current, baseline) = constructor_payload_function(&self.current, true)
            .zip(constructor_payload_function(&baseline, true))
            .filter(|((current, _), (baseline, _))| current == baseline)
            .map_or_else(
                || (self.current.to_string(), baseline.clone()),
                |((_, current), (_, baseline))| (current, baseline),
            );
        let Some((current, baseline)) = OwnerFold::read(&current).zip(OwnerFold::read(&baseline))
        else {
            return !body_names_self(&self.current) && !body_names_self(&baseline);
        };
        let reads_receiver = current.has_receiver() || baseline.has_receiver();
        let read = || {
            let (receiver, arguments) = if reads_receiver {
                let at = call.find(&format!(".{name}("))?;
                // The type was read through one borrow, so the value may be too.
                let value = value?.trim();
                let value = value.strip_prefix('&').unwrap_or(value);
                let called = format!("({value}){}", call.get(at..)?);
                let (receiver, arguments) = receiver_call(&called, self_type, name, constructors)?;
                (Some(receiver), arguments)
            } else {
                (None, invisible_call_arguments(call, name)?)
            };
            let changed = current.at(
                receiver.as_ref().filter(|_| current.has_receiver()),
                &current.call_values(&arguments)?,
            )?;
            let unchanged = baseline.at(
                receiver.as_ref().filter(|_| baseline.has_receiver()),
                &baseline.call_values(&arguments)?,
            )?;
            Some(changed != unchanged)
        };
        read().unwrap_or(!reads_receiver)
    }
}

/// Whether the text after the signature's opening brace spells `self`. String
/// literals count, since `format!("{self}")` reads the receiver.
fn body_names_self(owner: &str) -> bool {
    owner
        .split_once('{')
        .is_none_or(|(_, body)| contains_as_whole_word(body, "self"))
}
