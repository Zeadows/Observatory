use std::{env, process::ExitCode};

fn seconds(input: &str) -> Option<u64> {
    let (minutes, seconds) = input.split_once(':')?;
    if minutes.is_empty()
        || !minutes.bytes().all(|b| b.is_ascii_digit())
        || seconds.len() != 2
        || !seconds.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mins: u64 = minutes.parse().ok()?;
    let secs: u64 = seconds.parse().ok()?;
    (secs < 60)
        .then(|| mins.checked_mul(60)?.checked_add(seconds))
        .flatten()
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    match args
        .next()
        .filter(|_| args.next().is_none())
        .as_deref()
        .and_then(seconds)
    {
        Some(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("Enter a duration as minutes:seconds (00 to 59)");
            ExitCode::FAILURE
        }
    }
}
