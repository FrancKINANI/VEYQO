use std::process::exit;
use veyqo_core::Config;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() == 1 {
        println!("veyqo {}", veyqo_core::VERSION);
        return;
    }

    match args[1].as_str() {
        "config" => config_command(&args[2..]),
        _ => {
            println!("veyqo {}", veyqo_core::VERSION);
        }
    }
}

/// Handle the `config` subcommand.
///
/// Currently supports `config check <path>` which loads and validates a
/// `veyqo.toml` file, printing `config OK` on success or an error message
/// on failure.
fn config_command(args: &[String]) {
    if args.is_empty() || args[0] != "check" {
        eprintln!("usage: veyqo config check <path>");
        exit(1);
    }
    if args.len() < 2 {
        eprintln!("usage: veyqo config check <path>");
        exit(1);
    }

    let path = &args[1];
    match run_config_check(path) {
        Ok(()) => println!("config OK: {path}"),
        Err(err) => {
            eprintln!("config error: {err}");
            exit(1);
        }
    }
}

/// Load and validate a configuration file.
///
/// Returns `Ok(())` when the file parses and passes all validation rules,
/// or `Err` with a human-readable message when it does not.
fn run_config_check(path: &str) -> Result<(), String> {
    Config::load(path).map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_config_passes_check() {
        // An empty TOML string uses safe defaults and is valid.
        let path = std::env::temp_dir().join(format!("veyqo-test-{}.toml", std::process::id()));
        std::fs::write(&path, "").expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_ok(), "empty config should be valid");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_config_fails_check() {
        let path = std::env::temp_dir().join(format!("veyqo-test-{}.toml", std::process::id()));
        // `max_concurrent_agents = 0` is rejected by validation.
        std::fs::write(&path, "[workforce]\nmax_concurrent_agents = 0\n")
            .expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_err(), "zero concurrency should be rejected");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_config_file_fails_check() {
        let result = run_config_check("/nonexistent/path/to/config.toml");
        assert!(result.is_err(), "missing file should be rejected");
    }

    #[test]
    fn unknown_field_is_rejected() {
        let path = std::env::temp_dir().join(format!("veyqo-test-{}.toml", std::process::id()));
        std::fs::write(&path, "[project]\nnaem = \"typo\"\n").expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_err(), "unknown field should be rejected");

        let _ = std::fs::remove_file(&path);
    }
}
