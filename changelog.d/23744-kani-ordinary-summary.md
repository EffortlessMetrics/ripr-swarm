<!-- section: Internal / CI -->
- The internal Kani lane no longer reads a harness as verified when Kani's
  own summary line reports a failed or undetermined property under a success
  verdict, or when one harness block has more than one verdict line (#23744).
