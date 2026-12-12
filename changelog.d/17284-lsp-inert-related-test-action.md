<!-- section: Fixed -->
- Generic LSP clients that advertise `window.showDocument` and disabled
  code actions now see "Write targeted test: open best related test" as a
  disabled action, with the reason "Analysis snapshot changed; refresh
  analysis before using this action", when the current analysis cannot
  open that test. Before, the action disappeared without a reason. Clients
  without disabled-action support still get no action (#17284).
