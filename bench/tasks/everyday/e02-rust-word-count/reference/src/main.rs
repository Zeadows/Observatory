use std::{env, fs, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(path) = args.next().filter(|_| args.next().is_none()) else {
        eprintln!("Usage: wordcount FILE");
        return ExitCode::FAILURE;
    };
    match fs::read_to_string(&path) {
        Ok(text) => {
            println!("Lines: {}", text.lines().count());
            println!("Words: {}", text.split_whitespace().count());
            println!("Characters: {}", text.chars().count());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Could not read {:?}: {error}", path);
            ExitCode::FAILURE
        }
    }
}
