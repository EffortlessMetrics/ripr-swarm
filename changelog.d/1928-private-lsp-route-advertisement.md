<!-- section: Changed -->
- The language server no longer advertises or names the private
  `ripr/listActionableItems` request to a client that sends no valid
  `experimental.riprAgent` block. Such a client is pointed to
  `ripr check --format human-full` in delivery log messages, workspace status
  and diagnostic data. The request still answers when called (#1928).
