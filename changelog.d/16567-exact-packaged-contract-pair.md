<!-- section: Internal / CI -->
- `cargo xtask` candidate installation now retains the produced path-dependency
  archives beside the product archive, patches the locked offline install to
  their extracted package copies, validates their compiler provenance, and
  records both archive identities in custody evidence (#16567).
