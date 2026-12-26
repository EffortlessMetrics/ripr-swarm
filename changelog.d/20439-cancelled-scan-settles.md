<!-- section: Fixed -->
- MCP and CLI: a cancelled scan of a large workspace stops sooner. The module-role pass, the unreached-test-file walk and the trusted-macro scan read every source of a package without looking at the cancellation, so `ripr_refresh` stayed in flight for up to 30 seconds in a debug build after a cancel; they now stop at the next file (#20439).
