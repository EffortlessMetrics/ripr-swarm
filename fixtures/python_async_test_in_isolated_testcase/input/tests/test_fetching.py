import unittest

from fetching import fetch


class FetchTest(unittest.IsolatedAsyncioTestCase):
    async def test_fetch(self):
        self.assertEqual(5, await fetch(6))
