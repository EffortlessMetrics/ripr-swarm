<!-- section: Changed -->
- Python related-test search builds each test's searchable text once per run and checks every changed owner's name against it with one search, instead of dozens of searches over short import and assertion texts. Warm `ripr check` on pandas and django uses 11 to 16% less CPU, with identical output (#12515).
