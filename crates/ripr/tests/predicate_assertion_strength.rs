//! Rust predicate assertions over a changed discount boundary (RIPR-SPEC-0231).

#[path = "predicate_assertion_strength/bool_local_equality_strength.rs"]
mod bool_local_equality_strength;
#[path = "predicate_assertion_strength/inventory.rs"]
mod inventory;
#[path = "predicate_assertion_strength/lone_equality_twin.rs"]
mod lone_equality_twin;
#[path = "predicate_assertion_strength/matches_bool_equality_strength.rs"]
mod matches_bool_equality_strength;
#[path = "predicate_assertion_strength/matches_or_pattern_strength.rs"]
mod matches_or_pattern_strength;
#[path = "predicate_assertion_strength/whole_struct_equality_match.rs"]
mod whole_struct_equality_match;
