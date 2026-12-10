from wc_tool import main


def test_plain(capsys):
    main(["one two three"])
    assert capsys.readouterr().out.strip() == "3"


def test_unique_flag(capsys):
    main(["--unique", "a b a c b"])
    assert capsys.readouterr().out.strip() == "3"


def test_unique_is_case_sensitive(capsys):
    main(["--unique", "A a"])
    assert capsys.readouterr().out.strip() == "2"
