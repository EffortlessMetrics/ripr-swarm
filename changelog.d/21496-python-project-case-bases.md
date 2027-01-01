<!-- section: Fixed -->
- Python: tests in a class that extends the project's own test base class (`class StatsTest(WgerTestCase)`) or Django REST framework's `APITestCase` are now read. Code that only such tests cover no longer says that no test reaches it. (#21496)
