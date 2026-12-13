# Request

can you make me a little Rust command line tool that counts what's in a text file? Put the Cargo project here and call the program wordcount. I want to pass it one UTF-8 file path and get three lines like Lines: 2, Words: 5, Characters: 21, one count per line in that order. Count a final line even if it has no newline, split words on whitespace, and count Unicode characters including whitespace. A missing file should give an error and a nonzero exit.
