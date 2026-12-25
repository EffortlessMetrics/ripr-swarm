import unittest

from src.ledger import Ledger


class LedgerTest(unittest.TestCase):
    def test_add(self):
        ledger = Ledger.start()
        added = ledger.add(3)
        self.assertEqual(3, added)
