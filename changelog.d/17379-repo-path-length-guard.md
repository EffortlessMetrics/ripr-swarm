<!-- section: Internal / CI -->
- Judged-panel generation directories under `metrics/` use a 16-character name
  instead of the full digest, the four superseded generations were removed, and
  `cargo xtask check-file-policy` refuses any repository path over 165 UTF-16
  code units so a Windows Git checkout stays under the 260-character limit (#17379).
