//! Registered-edge evidence rows as the Bun bridge producer sees them (#6434).
//!
//! The reader lives in `analysis::language::registered_edge_evidence`, outside
//! the TypeScript feature gate; the producer tests stay here.

#[cfg(test)]
pub(crate) use crate::analysis::language::registered_edge_evidence::parse_registered_edge;
#[cfg(test)]
pub(crate) use crate::analysis::language::registered_edge_evidence::registered_edge_evidence_values;

#[cfg(test)]
mod tests;
