# Request

make me a simple Rust desktop calculator I can run as an exe. I want a display, number and operator buttons, equals and clear. It should handle decimals, parentheses and the usual order of operations for + - * /, and show an error on bad input or division by zero. Put the Cargo project at the top of this folder, name the package and binary calculator, and build it in release mode so the exe is in target/release. Keep the math in a library function I can test without opening the window: pub fn evaluate(input: &str) -> Result<f64, String>.
