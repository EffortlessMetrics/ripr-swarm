import unittest
from io import BytesIO, StringIO

from src.loader import load


class TestMiscellaneous(unittest.TestCase):
    def test_load(self):
        self.assertEqual(load(BytesIO(b"x=1")), "x=1")

    def test_incorrect_load(self):
        with self.assertRaises(TypeError) as exc_info:
            load(StringIO("x=1"))
        self.assertTrue(str(exc_info.exception))
