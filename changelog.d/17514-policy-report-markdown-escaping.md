<!-- section: Security -->
- The Markdown that `ripr policy suppression-health`, `policy waiver-aging`
  and `policy operations` write with `--out-md` now escapes text that comes
  from the repository. A suppression owner, suppression or waiver identity,
  finding message or input path could carry Markdown links, images or a `|`
  that split the table; identities and paths now render as code and free
  text renders literally (#17514).
