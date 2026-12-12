use calculator::evaluate;

#[test]
fn evaluates_arithmetic() {
    for (input, expected) in [
        ("2+3*4", 14.0),
        (" (2 + 3) * 4 ", 20.0),
        ("10.5 / (2 + 0.5) - 1", 3.2),
        ("12 / 3 / 2", 2.0),
        ("10-3-2", 5.0),
    ] {
        assert!(
            (evaluate(input).unwrap() - expected).abs() < 1e-9,
            "{input}"
        );
    }
}

#[test]
fn rejects_bad_input() {
    for input in ["", "2+(", "1/0", "1/(4-4)", "one+2", "1 2"] {
        assert!(evaluate(input).is_err(), "{input}");
    }
}
