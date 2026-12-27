//! Built-in agent adapter presets and adapter resolution.
//!
//! Presets are starting points. Any other agent can be added in `veyqo.toml`
//! with an `[adapters.<name>]` entry that gives a command and arguments.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use veyqo_core::{AdapterConfig, HarnessError};

use crate::{AgentAdapter, CommandAgent, FakeAgent};

/// Names of the built-in adapter presets.
pub const PRESET_NAMES: &[&str] = &["fake", "opencode", "codex", "claude", "gemini", "freebuff"];

/// Resolved settings for one agent adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterSpec {
    /// Adapter name.
    pub name: String,
    /// Program to run. `None` means the built-in fake agent.
    pub program: Option<String>,
    /// Arguments with `{prompt}` / `{workspace}` placeholders.
    pub args: Vec<String>,
}

/// Return the built-in preset for a name, if one exists.
pub fn preset(name: &str) -> Option<AdapterSpec> {
    let (program, args): (&str, &[&str]) = match name {
        "fake" => {
            return Some(AdapterSpec {
                name: "fake".to_owned(),
                program: None,
                args: Vec::new(),
            });
        }
        "opencode" => ("opencode", &["run", "{prompt}"]),
        "codex" => ("codex", &["exec", "{prompt}"]),
        "claude" => ("claude", &["-p", "{prompt}"]),
        "gemini" => ("gemini", &["-p", "{prompt}"]),
        "freebuff" => ("freebuff", &["--print", "--prompt", "{prompt}"]),
        _ => return None,
    };
    Some(AdapterSpec {
        name: name.to_owned(),
        program: Some(program.to_owned()),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
    })
}

/// Resolve an adapter name against config overrides and built-in presets.
pub fn resolve_adapter(
    name: &str,
    overrides: &BTreeMap<String, AdapterConfig>,
) -> Result<AdapterSpec, HarnessError> {
    if let Some(config) = overrides.get(name) {
        let program = config.command.trim();
        if program.is_empty() {
            return Err(HarnessError::Config(format!(
                "adapters.{name}.command must not be empty"
            )));
        }
        return Ok(AdapterSpec {
            name: name.to_owned(),
            program: Some(program.to_owned()),
            args: config.args.clone(),
        });
    }

    preset(name).ok_or_else(|| {
        HarnessError::Config(format!(
            "unknown agent adapter {name:?}; use a preset ({}) or add [adapters.{name}] with command and args",
            PRESET_NAMES.join(", ")
        ))
    })
}

/// Build an agent adapter from its name and config overrides.
pub fn build_adapter(
    name: &str,
    overrides: &BTreeMap<String, AdapterConfig>,
) -> Result<Arc<dyn AgentAdapter>, HarnessError> {
    let spec = resolve_adapter(name, overrides)?;
    match spec.program {
        None => Ok(Arc::new(FakeAgent::new())),
        Some(program) => Ok(Arc::new(CommandAgent::new(name, program, spec.args))),
    }
}

/// Return true if a program can be found on `PATH` or at an explicit path.
pub fn program_on_path(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        if dir.join(program).is_file() {
            return true;
        }
        #[cfg(windows)]
        {
            if dir.join(format!("{program}.exe")).is_file() {
                return true;
            }
        }
        false
    })
}
