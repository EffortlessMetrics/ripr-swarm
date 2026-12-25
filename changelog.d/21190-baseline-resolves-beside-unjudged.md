<!-- section: Fixed -->
- `ripr baseline diff` and `ripr baseline update --remove-resolved` now resolve a baselined gap that was fixed or deleted when another function in the same change holds code ripr cannot judge. Before, one such function kept every absent entry in the baseline. A gap whose own function can no longer be judged still stays, and the reason names that function (#21190).
