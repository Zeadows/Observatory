use std::{env, process::ExitCode};

fn run() -> Result<f64, String> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [value, from, to] = args.as_slice() else {
        return Err("Usage: temperature VALUE C|F C|F".into());
    };
    temperature::convert(
        value.parse().map_err(|_| "Invalid number")?,
        from.parse().map_err(|_| "Invalid source unit")?,
        to.parse().map_err(|_| "Invalid target unit")?,
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
