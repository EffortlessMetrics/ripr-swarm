<!-- section: Fixed -->
- Remaining `target/ripr` artifact readers in CLI, output, agent status, first-pr, first-useful-action, and MCP repair now refuse FIFOs, device links, and symlink leaves and cap reads through the bounded repository readers instead of unbounded `fs::read` (#19218).
