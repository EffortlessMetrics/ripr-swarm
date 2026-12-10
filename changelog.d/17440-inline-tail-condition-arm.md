<!-- section: Fixed -->
- An exact Rust assertion can now credit a changed arm of a one-line tail
  `if` when the same edit moves its threshold. The test input must select
  that arm in both versions and pin one of its two different values. The
  threshold keeps its own boundary verdict (#17440).
