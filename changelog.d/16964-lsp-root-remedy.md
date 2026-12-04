<!-- section: Fixed -->
- In an editor, the warning for a workspace outside a Git work tree (or a bare repository) now says to open a folder inside a Git repository instead of suggesting `--root <path>`, which `ripr lsp` does not accept. The command line keeps its `--root` advice (#16964).
