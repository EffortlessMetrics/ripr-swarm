<!-- section: Fixed -->
- A timed-out `git` call now terminates a wrapper script's child processes,
  not only the wrapper itself, so corporate or version-manager git shims no
  longer leave a sleeping helper running after `ripr check` returns (#20786).