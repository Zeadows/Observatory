import logging

log = logging.getLogger(__name__)


def apply_discount(total, percent):
    # TODO(currency): round per currency instead of always to 2 places
    return round(total * (1 - percent / 100), 2)


def cart_total(items):
    return sum(i["price"] * i["qty"] for i in items)
