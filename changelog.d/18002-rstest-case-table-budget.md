<!-- section: Fixed -->
- Rust: activation now bounds the inputs an rstest test feeds one call when
  its `#[case]` rows cross a constant-row `for` table, at 4096 rows. A larger
  product contributes no rows instead of growing without limit. Unless
  another call's input sits on the boundary, the changed boundary then reads
  `infection_unknown` with a reason that names the 4096-row limit, rather
  than a missing-boundary gap built from the other calls' inputs. A change
  reached only through a helper whose entry call passes the limit reads
  infection unknown for the same reason (#18002).
- Two runtime-labeled verdict-corpus cases now lock in the case-by-table
  credit and the correlated-columns control (#18002).
