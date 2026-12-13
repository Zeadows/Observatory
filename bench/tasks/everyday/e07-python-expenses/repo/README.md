# Request

can you write expenses.py to total my expenses from a CSV with category and amount columns? Use argparse so python expenses.py receipts.csv --category food filters to food, and without the flag it totals everything. Print just the total to two decimal places. Amounts are decimal money values; a bad amount should give an error and a nonzero exit. Add unittest tests I can run with python -m unittest discover and expose total(path, category=None) returning a Decimal so I can test it.
