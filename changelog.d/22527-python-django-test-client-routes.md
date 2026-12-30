<!-- section: Added -->
- Python: a changed Django view lists the tests that request its URL through the test client (`self.client.get("/price/3/")`, `reverse("price")`), instead of saying that no test reaches it. The finding stays "cannot tell": RIPR does not compare the response with the change. (#22527)
