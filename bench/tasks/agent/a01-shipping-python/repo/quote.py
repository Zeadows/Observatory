from fees import shipping_fee


def quote_total(prices):
    subtotal = sum(prices)
    return subtotal + shipping_fee(subtotal)
