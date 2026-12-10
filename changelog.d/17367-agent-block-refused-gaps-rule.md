<!-- section: Changed -->
- The `ripr init --agents` block now says what to do with `verify=refused`
  from the report it actually reads: with gap rows, return to FIND; with
  `gaps=0`, STOP and report the `limits=` as unproven. Before, one line said
  every `verify=refused` means STOP while the next said to return to FIND
  when gaps remain, and the STOP rule quoted "Analyzer limit" wording that
  only human output prints. The agent quickstart now gives the block's real
  size (about 3.4 KB, roughly 900 tokens, not 700) (#17367).
