from billing.totals import compute_total
from billing.invoice import invoice_total
from billing.report import report


def test_compute_total():
    assert compute_total([(2, 3), (1, 4)]) == 10


def test_invoice():
    assert invoice_total({"lines": [(1, 5)]}) == 5


def test_report():
    assert report([{"lines": [(1, 1)]}]) == [1]
