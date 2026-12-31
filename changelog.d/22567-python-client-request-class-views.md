<!-- section: Fixed -->
- Python: a Django test client request (`self.client.get("/price/3/")`) no longer counts as a call of the `get` method of every class view. When RIPR can read where the test's requests lead, only the tests that request the view's own URL are listed for it. (#22567)
