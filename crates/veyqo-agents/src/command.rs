//! Generic command agent: runs any external agent CLI for one task.

use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use veyqo_core::{AgentSession, HarnessError};

use crate::{
    AgentAdapter, AgentControl, AgentEvent, AgentRequest, AgentSessionHandle, OutputStream,
};

/// An agent that runs an external command.
///
/// Each `{prompt}` placeholder in `args` is replaced with the task prompt. If
/// no argument contains `{prompt}`, the prompt is written to stdin. Each
/// `{workspace}` placeholder is replaced with the workspace path.
#[derive(Debug, Clone)]
pub struct CommandAgent {
    name: String,
    program: String,
    args: Vec<String>,
}

impl CommandAgent {
    /// Create a command agent.
    pub fn new(name: impl Into<String>, program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            name: name.into(),
            program: program.into(),
            args,
        }
    }

    /// Program that this adapter runs.
    pub fn program(&self) -> &str {
        &self.program
    }
}

fn render_args(args: &[String], prompt: &str, workspace: &str) -> (Vec<String>, bool) {
    let mut prompt_in_args = false;
    let rendered = args
        .iter()
        .map(|arg| {
            if arg.contains("{prompt}") {
                prompt_in_args = true;
            }
            arg.replace("{prompt}", prompt)
                .replace("{workspace}", workspace)
        })
        .collect();
    (rendered, prompt_in_args)
}

async fn stream_lines<R: AsyncRead + Unpin>(
    reader: R,
    stream: OutputStream,
    tx: mpsc::UnboundedSender<AgentEvent>,
) {
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&buffer);
                let line = text.trim_end_matches(['\r', '\n']).to_owned();
                if !line.is_empty() && tx.send(AgentEvent::Output { stream, line }).is_err() {
                    break;
                }
            }
        }
    }
}

enum WaitOutcome {
    Exited(std::io::Result<std::process::ExitStatus>),
    Stopped,
    TimedOut,
}

#[async_trait]
impl AgentAdapter for CommandAgent {
    fn name(&self) -> &str {
        &self.name
    }

    async fn start(&self, request: AgentRequest) -> Result<AgentSessionHandle, HarnessError> {
        let workspace = request.workspace.to_string_lossy().into_owned();
        let (args, prompt_in_args) = render_args(&self.args, &request.prompt, &workspace);

        let mut command = Command::new(&self.program);
        command
            .args(&args)
            .current_dir(&request.workspace)
            .stdin(if prompt_in_args {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn().map_err(|error| {
            HarnessError::Adapter(format!(
                "cannot start agent {:?} with command {:?}: {error}",
                self.name, self.program
            ))
        })?;

        let process_id = child.id();
        let mut session = AgentSession::new(request.task_id, request.employee_id, &self.name);
        session.process_id = process_id;

        let (tx, rx) = mpsc::unbounded_channel();
        let (stop_tx, mut stop_rx) = oneshot::channel();
        let prompt = request.prompt;
        let timeout = request.timeout;
        let stdin_payload = (!prompt_in_args).then_some(prompt);

        tokio::spawn(async move {
            let _ = tx.send(AgentEvent::Started { pid: process_id });

            if let Some(mut stdin) = child.stdin.take() {
                if let Some(payload) = stdin_payload {
                    let _ = stdin.write_all(payload.as_bytes()).await;
                    let _ = stdin.write_all(b"\n").await;
                }
                drop(stdin);
            }

            let out_task = child
                .stdout
                .take()
                .map(|stdout| tokio::spawn(stream_lines(stdout, OutputStream::Stdout, tx.clone())));
            let err_task = child
                .stderr
                .take()
                .map(|stderr| tokio::spawn(stream_lines(stderr, OutputStream::Stderr, tx.clone())));

            let outcome = tokio::select! {
                result = child.wait() => WaitOutcome::Exited(result),
                _ = &mut stop_rx => WaitOutcome::Stopped,
                _ = tokio::time::sleep(timeout) => WaitOutcome::TimedOut,
            };

            let (exit_code, success) = match outcome {
                WaitOutcome::Exited(Ok(status)) => (status.code(), status.success()),
                WaitOutcome::Exited(Err(_)) => (None, false),
                WaitOutcome::Stopped | WaitOutcome::TimedOut => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    (None, false)
                }
            };

            if let Some(task) = out_task {
                let _ = task.await;
            }
            if let Some(task) = err_task {
                let _ = task.await;
            }

            let _ = tx.send(AgentEvent::Finished { exit_code, success });
        });

        Ok(AgentSessionHandle {
            session,
            events: rx,
            control: AgentControl::new(stop_tx),
        })
    }
}
