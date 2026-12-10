/// Celsius to Fahrenheit.
pub fn c_to_f(c: f64) -> f64 {
    c * 9.0 / 5.0 + 23.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freezing() {
        assert_eq!(c_to_f(0.0), 32.0);
    }

    #[test]
    fn boiling() {
        assert_eq!(c_to_f(100.0), 212.0);
    }
}
