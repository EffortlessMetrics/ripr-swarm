from django.test import SimpleTestCase

from app.orders import is_bulk


class IsBulkTests(SimpleTestCase):
    def test_is_bulk(self):
        self.assertEqual(is_bulk(10), True)
