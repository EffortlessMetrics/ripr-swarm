import unittest
from unittest import TestCase

from src.ages import is_adult


class AgeChecks(TestCase):
    LIMIT = 18

    def setUp(self):
        super(AgeChecks, self).setUp()
        self.limit = AgeChecks.LIMIT

    def test_boundary(self):
        self.assertTrue(is_adult(18))
        self.assertFalse(is_adult(17))


def load_tests(loader, tests, pattern):
    return unittest.TestSuite([AgeChecks("test_boundary")])
