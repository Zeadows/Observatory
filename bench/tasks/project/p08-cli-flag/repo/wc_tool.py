import argparse


def count_words(text):
    return len(text.split())


def main(argv=None):
    p = argparse.ArgumentParser(description="Count words in a text.")
    p.add_argument("text")
    args = p.parse_args(argv)
    print(count_words(args.text))


if __name__ == "__main__":
    main()
