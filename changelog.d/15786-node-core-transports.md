<!-- section: Internal / CI -->
- The network-policy scanner now sees Node core transports (`http.request(`,
  `tls.connect(`, `net.connect(`) and scans `.cjs` surfaces, with the two
  current loopback qualification hits allowlisted with owners and reasons, so
  a JS/TS file can no longer open a connection outside the reviewed inventory
  (#15786).
