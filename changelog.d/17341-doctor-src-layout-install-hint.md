<!-- section: Fixed -->
- `ripr doctor`: on a `src/`-layout Python project whose package nothing makes importable yet, the passing pytest line now names the editable install the printed verify command needs (`python -m pip install -e .`, or the project virtualenv or `uv` form), which is the reason such a finding's verify confidence reads `medium` (#17341).
