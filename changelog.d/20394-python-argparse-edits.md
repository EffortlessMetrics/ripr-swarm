<!-- section: Fixed -->
- **Python:** in an `argparse` command, a changed option default no longer
  reads `exposed` when every related test passes that option, and a changed
  `parser.error("..")` text no longer reads `exposed` from an assertion on the
  exit status. ripr asks for an argument list without the option, or for an
  assertion on standard error (#20394).
