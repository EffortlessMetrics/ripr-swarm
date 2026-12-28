<!-- section: Fixed -->
- Python no longer credits a test that calls the changed function with the telling input but checks something the result does not decide, such as `assert isinstance(fee(5), str) is True` or a call only in the failure message. Before, such a finding read `exposed`; now it names the check to add (#22250).
