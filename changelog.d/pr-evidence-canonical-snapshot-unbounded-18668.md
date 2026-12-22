<!-- section: Fixed -->

- `ripr pr-evidence --canonical-delta` now materializes unbounded canonical snapshots (bypassing `RIPR_PILOT_SEAM_BUDGET`, the pilot default seam cap, the pilot repo-exposure byte cap, and packet-only summary scans), and treats a base revision subtree that is absent at base as an empty snapshot instead of failing (#18668).
