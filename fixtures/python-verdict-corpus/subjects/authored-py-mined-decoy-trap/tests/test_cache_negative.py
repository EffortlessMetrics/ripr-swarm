import unittest

from mined.cache_negative import NegativeOther


class NegativeOtherTest(unittest.TestCase):
    def test_other_get(self):
        self.assertEqual(NegativeOther().get("missing", 7), 7)


if __name__ == "__main__":
    unittest.main()
