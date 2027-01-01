<!-- section: Internal / CI -->
- The help-proof tests let Cargo choose the job count when they build the
  candidate `ripr`. `--jobs 1` had pushed that build past its 600 s step
  budget in the merge queue (#18271, #19897, #19882).
