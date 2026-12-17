<!-- section: Changed -->
- On a first run, `ripr check` prints the Evidence legend once as its own
  `Evidence terms` block above `Start here:`, instead of inside the finding,
  so the finding, its missing evidence and its next action stay together and
  an 80x24 terminal ends on the finding's next command rather than on the
  glossary. The digest keeps a one-line `Terms:` pointer beside the evidence
  (#17185, #17835).
