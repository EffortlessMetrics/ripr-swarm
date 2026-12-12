<!-- section: Internal / CI -->
- `.github/workflows/routed-rust.yml` runs product-independent workflow and
  agent-skill source policy during H admission, removing the default xtask and
  fixture dependency preparation there. Full native policy and product
  qualification remain required on G. The CI replacement entrypoint maps the
  remaining implementation and proof owners (#17709, #11566).
