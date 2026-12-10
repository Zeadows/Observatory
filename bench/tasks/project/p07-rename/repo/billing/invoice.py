from billing.totals import calc_total


def invoice_total(inv):
    return calc_total(inv['lines'])
