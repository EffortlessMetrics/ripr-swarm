<!-- section: Fixed -->
- Perl: on macOS and other non-Linux Unix platforms, a managed Perl facts exporter that times out or is cancelled no longer leaves its child processes running; ripr finds the exporter's descendants through a bounded `ps` listing and stops them before ending the exporter itself (#19417).
