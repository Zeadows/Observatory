from decimal import Decimal
from pathlib import Path
import tempfile
import unittest

from expenses import total


class ExpensesTests(unittest.TestCase):
    def test_category_and_total(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "receipts.csv"
            path.write_text("category,amount\nfood,1.25\nbus,2.50\n", encoding="utf-8")
            self.assertEqual(total(path), Decimal("3.75"))
            self.assertEqual(total(path, "bus"), Decimal("2.50"))
