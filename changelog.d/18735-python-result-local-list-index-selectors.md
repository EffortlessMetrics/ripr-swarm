<!-- section: Changed -->

- Python method-result locals now emit `#<index>` selectors for the changed elements of a list literal that the method returns as written, scan selector writes once per owner line in large assignment chains, parse `setattr` argument boundaries with a depth-0 comma scan, and pass the same result selectors into repo-mode behavior alignment as check mode (#18735).