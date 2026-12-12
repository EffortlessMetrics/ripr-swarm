<!-- section: Fixed -->
- At a root with several Python packages and Python not enabled, the `--root <package>` hint now says that tests in the other packages are not read, and when your changes span several packages it names each one and points at enabling Python at the root instead of suggesting only the first package (#17537).
