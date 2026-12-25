<!-- section: Fixed -->
- **Python:** a `def` or `class` under a module-level `if` or `try` now owns
  its changed lines. With one binding of its name, or in the `else` arm of
  `if TYPE_CHECKING:`, a test can discriminate the edit as for a top-level
  definition; when both arms or a rebind make the running definition unknown,
  the finding is `static_unknown` and says so instead of reporting
  module-level behavior (#20409).
