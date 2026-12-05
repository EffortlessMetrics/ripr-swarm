<!-- section: Changed -->
- The Python fixture-isolation read resolves module names through a per-run
  index of workspace files instead of rescanning every file for each module it
  follows, so the pandas warm check is back from about 20 s to 3.7 s on 4 cores
  with byte-identical output (#12515).
