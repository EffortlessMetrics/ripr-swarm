#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
//! #5341 control 10: public projections read shared `Arc<RelatedTestGrip>` backing.

#[cfg(test)]
mod tests;
