<!-- section: Internal / CI -->
- The TypeScript mutation spot-check reads a Stryker report only when that run's unmutated tests passed and its Stryker exited 0. A package whose setup stopped now records a `not_run` baseline, and a report file already present in the checkout is no longer scored (#17792).
