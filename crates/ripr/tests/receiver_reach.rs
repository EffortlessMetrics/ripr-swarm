//! Public API controls for receiver and helper call-path identity (#12914).
//!
//! Each suite keeps its fixtures, assertions and private scratch namespace.

mod receiver_reach {
    mod crate_qualified_receiver;
    mod inventory;
    mod local_receiver_helper_reach;
    mod method_helper_reach;
}
