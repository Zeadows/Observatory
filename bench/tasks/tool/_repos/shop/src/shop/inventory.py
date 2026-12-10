import logging


class InsufficientStock(Exception):
    pass


log = logging.getLogger(__name__)


def reserve_items(stock, sku, qty):
    if stock.get(sku, 0) < qty:
        raise InsufficientStock(sku)
    stock[sku] -= qty
    return stock[sku]
