from billing.totals import calc_total


def report(invs):
    return [calc_total(i['lines']) for i in invs]
