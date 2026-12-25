<!-- section: Fixed -->
- The released Windows `ripr.exe` no longer needs the Visual C++
  Redistributable. On a Windows machine without it, `ripr` ended before it
  printed anything; this covers the archive, the npm and PyPI packages and the
  server the VS Code extension downloads (#20837).
