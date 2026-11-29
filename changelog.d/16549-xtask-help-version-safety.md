<!-- section: Internal / CI -->
- `cargo xtask` now reports the workspace version, routes affected command
  informational requests to help without executing command bodies, and rejects
  trailing arguments on the no-argument publish commands instead of touching
  publish receipts (#16549, #16559, #16566).
