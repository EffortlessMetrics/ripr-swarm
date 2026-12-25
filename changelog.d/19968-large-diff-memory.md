<!-- section: Fixed -->
- A `ripr check` over a very large Rust diff needs far less memory, and spends
  less time around classification. Each finding kept a file path for every
  value its related tests supply, plus unused list capacity, and the run copied
  every finding once only to count them. Same-file helper credit also parsed a
  test file again for each test that asked about a helper. No verdict changes
  (#19968).
