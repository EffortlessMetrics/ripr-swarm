<!-- section: Fixed -->
- The repair-start line of `ripr check` classifies only the seams of the
  selected finding's owner instead of every seam in its file: no other seam
  can bind that finding, and the spot count it reports still covers the
  whole file. A warm polkadot-sdk check whose finding sits in a large file
  dropped from about 24.6 s to 18.9 s, with identical output (#18343).
