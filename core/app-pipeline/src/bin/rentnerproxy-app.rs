use std::{env, io, path::PathBuf, process::ExitCode};

use rentnerproxy_app_pipeline::package::validate_app_definition;

const USAGE: &str = "Usage: rentnerproxy-app validate [app.json|app.config.json]\n\
    Defaults to app.json, or app.config.json in an unbuilt app project.";

fn run() -> io::Result<()> {
    let mut arguments = env::args_os().skip(1);
    let command = arguments.next();
    if command
        .as_deref()
        .is_none_or(|command| command == "--help" || command == "-h")
    {
        println!("{USAGE}");
        return Ok(());
    }
    if command.is_none_or(|command| command != "validate") {
        return Err(io::Error::other(USAGE));
    }
    let path = match arguments.next() {
        Some(path) if path == "--help" || path == "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        Some(path) => PathBuf::from(path),
        None => {
            let manifest = PathBuf::from("app.json");
            if manifest.try_exists()? {
                manifest
            } else {
                PathBuf::from("app.config.json")
            }
        }
    };
    if arguments.next().is_some() {
        return Err(io::Error::other(USAGE));
    }
    let source_config = path
        .file_name()
        .is_some_and(|name| name == "app.config.json");
    validate_app_definition(&path, source_config)?;
    if source_config {
        println!(
            "Validated {} and its OpenAPI document. Missing target and source use local defaults.",
            path.display()
        );
    } else {
        println!("Validated {} and its OpenAPI document.", path.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
