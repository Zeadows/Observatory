pub fn convert(value: f64, from: char, to: char) -> Result<f64, String> {
    if !value.is_finite() {
        return Err("Enter a finite number".into());
    }
    match (from, to) {
        ('C', 'C') | ('F', 'F') => Ok(value),
        ('C', 'F') => Ok(value * 1.8 + 32.0),
        ('F', 'C') => Ok((value - 32.0) / 1.8),
        _ => Err("Units must be C or F".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::convert;

    #[test]
    fn boiling_and_freezing() {
        assert_eq!(convert(100.0, 'C', 'F'), Ok(212.0));
        assert_eq!(convert(32.0, 'F', 'C'), Ok(0.0));
    }
}
