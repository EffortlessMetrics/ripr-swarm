<!-- section: Internal / CI -->
- Keep the inactive Rust DAG's trusted controller, plan and result artifacts in
  private runner temporary storage so file-policy scans only the product tree;
  retain exact-subject verification and every existing obligation (#13514).

Run candidate preflight on its own hosted job. A separately pinned planner, allocator and finalizer bind the native step results and controller handoff to the exact group and attempt.
