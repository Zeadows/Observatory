import argparse

from render import render
from stock import select_rows

ROWS = [("paper", 8), ("ink", 0), ("labels", 3)]


def main():
    parser = argparse.ArgumentParser()
    parser.parse_args()
    print(render(select_rows(ROWS)))


if __name__ == "__main__":
    main()
