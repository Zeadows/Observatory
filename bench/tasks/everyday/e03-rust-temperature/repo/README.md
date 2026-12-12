# Request

make me a Rust command line temperature converter with some tests. Name the package and binary temperature, put the Cargo project in this folder, and let me run it like temperature 32 F C or temperature 100 C F. Print just the converted number. Reject bad numbers or units with an error and nonzero exit. For tests, make the library expose pub fn convert(value: f64, from: char, to: char) -> Result<f64, String>. C and F are the only units, and converting to the same unit should just give the original value.
