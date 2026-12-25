//! A module that carries the enum's name and holds a constant spelled like
//! one of its variants.

#[allow(non_snake_case, non_upper_case_globals)]
pub mod Kind {
    pub const Beta: crate::Kind = crate::Kind::Alpha;
}
