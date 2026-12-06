<!-- section: Changed -->
- The seam-start commit step in `ripr check` reads HEAD and its list of
  changed tracked files once for both of its checks instead of twice, so a
  one-line diff on a small crate runs 31 Git processes instead of 35, and
  both checks see the same snapshot (follow-up to #17121).
