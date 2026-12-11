import unittest

from app.orders import is_bulk


class LoggingMixin:
    def note(self, text):
        return text


class NotesTests(LoggingMixin, unittest.TestCase):
    def test_note(self):
        self.assertEqual(self.note('a'), 'a')


class IsBulkTests(unittest.TestCase):
    def test_is_bulk(self):
        self.assertTrue(is_bulk(10))
