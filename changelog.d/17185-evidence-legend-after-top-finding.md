<!-- section: Changed -->
- On a first run, `ripr check` prints the Evidence legend once as its own
  `Evidence terms` block after the top finding and its routes, instead of
  inside the finding, so the finding, its missing evidence and its next
  action stay together. The digest keeps a one-line `Terms:` pointer
  beside the evidence (#17185).
