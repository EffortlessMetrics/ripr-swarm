<!-- section: Fixed -->
- A moved limit written on the left (`10 <= v` changed to `11 <= v`) asks for
  the input that tells the two versions apart, `v == 10`, and a test at that
  input is credited. `ripr check` asked for `v == 11`, where both versions
  return the same result (#21954).
