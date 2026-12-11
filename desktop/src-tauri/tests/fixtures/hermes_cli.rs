//! Synthetic CLI for testing Windows subprocess arguments. No Hermes state.
use std::{env, fs, io, process};

fn main() {
    assert!(fs::metadata("fixture-marker").is_ok_and(|m| m.is_file()));
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (action, key, value) = match args.as_slice() {
        ["--profile", "default", "config", action, key, value] => (*action, *key, *value),
        [
            "--profile",
            "default",
            "config",
            "set",
            "--force",
            "model",
            value,
        ] => ("set", "model", *value),
        _ => process::exit(90),
    };
    assert!(
        matches!(key, "model" | "onboarding.run" | "onboarding.step")
            || key
                .strip_prefix("providers.ez-ai-llm-")
                .is_some_and(|s| { s.len() == 20 && s.bytes().all(|b| b.is_ascii_hexdigit()) })
    );
    match (action, value) {
        ("get", "--json") => match fs::read_to_string(key) {
            Ok(text) => println!("{text}"),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                eprintln!("Config key not set: {key}");
                process::exit(1);
            }
            Err(err) => panic!("{err}"),
        },
        ("set", json) => fs::write(key, json).unwrap(),
        _ => process::exit(91),
    }
}
