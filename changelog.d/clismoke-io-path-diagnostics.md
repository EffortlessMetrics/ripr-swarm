<!-- section: Internal / CI -->
- `cli_smoke` scratch-backed fixture I/O errors now name the operation and path,
  so hosted shard failures remain diagnosable instead of surfacing a bare
  `NotFound` error (#16575).
