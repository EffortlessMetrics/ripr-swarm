<!-- section: Internal / CI -->
- The Rust product risk pack and panic checks now cover `ripr-contract` source.
  Its analysis changes select the same fixture proof, evidence warnings and
  local golden checks as analysis changes in `ripr`. Proof routing checks
  both paths of a move so the source keeps its required proof (#20801).
