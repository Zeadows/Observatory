use temperature::convert;

#[test]
fn converts_both_directions_and_identity() {
    for (value, from, to, expected) in [
        (-40.0, 'C', 'F', -40.0),
        (98.6, 'F', 'C', 37.0),
        (12.25, 'C', 'C', 12.25),
        (78.9, 'F', 'F', 78.9),
    ] {
        assert!((convert(value, from, to).unwrap() - expected).abs() < 1e-9);
    }
}

#[test]
fn rejects_unknown_units() {
    assert!(convert(5.0, 'K', 'K').is_err());
    assert!(convert(5.0, 'C', 'K').is_err());
}
