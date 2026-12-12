<!-- section: Fixed -->
- The repair-start line of `ripr check` classifies only the seams that can
  bind the selected finding (those its owner names, plus those of findings
  competing for them) instead of every seam in its file; the spot count it
  reports still covers the whole file. A polkadot-sdk check whose finding
  sits in a large file dropped from about 24.7 s to 18.1 s warm and 49.5 s
  to 43.1 s cold, with byte-identical output (#18343).
