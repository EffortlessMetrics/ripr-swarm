<!-- section: Fixed -->
- `ripr doctor` on a host whose PATH has `python3` but no `python` (Debian,
  Ubuntu, macOS) now says so: the pytest line reads "no `python` command on
  PATH, which the printed verify command runs" and names the two routes that
  work (a project virtualenv, which the verify command then names, or running
  the printed command with `python3`). It used to say "python -m pytest not
  available" and suggest `python -m pip install pytest`, which fails the same
  way. The printed verify command is unchanged (#17729).
