from unittest import TestCase

from src.ages import is_adult
from tests import helpers


class AgeChecks(TestCase):
    def test_boundary(self):
        self.assertTrue(is_adult(18))
        self.assertFalse(is_adult(17))


helpers.soften(AgeChecks)
