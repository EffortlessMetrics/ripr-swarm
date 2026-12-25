<!-- section: Fixed -->
- **Python:** a `def` or `class` under a module-level `if` or `try` now owns
  its changed lines. In the `else` arm of `if TYPE_CHECKING:` a test can
  discriminate the edit as for a top-level definition. A definition that may be
  missing, such as one under `if sys.platform == ..:`, is `exposed` only
  through a test that fails without it. When both arms or a rebind make the
  running definition unknown, the finding is `static_unknown` and says so
  instead of reporting module-level behavior (#20409).
