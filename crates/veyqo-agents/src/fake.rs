//! Deterministic fake agent for tests and offline demos.

use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};
use veyqo_core::{AgentSession, HarnessError};

use crate::{
    AgentAdapter, AgentControl, AgentEvent, AgentRequest, AgentSessionHandle, OutputStream,
};

/// A fake agent that emits fixed events and succeeds.
///
/// If the prompt contains the fail marker (default `FAKE_FAIL`), the run fails
/// with exit code 1. This makes retries and failures testable.
#[derive(Debug, Clone)]
pub struct FakeAgent {
    name: String,
    delay: Duration,
    fail_marker: String,
}

impl FakeAgent {
    /// Create a fake agent named `fake`.
    pub fn new() -> Self {
        Self {
            name: "fake".to_owned(),
            delay: Duration::from_millis(5),
            fail_marker: "FAKE_FAIL".to_owned(),
        }
    }

    /// Set the delay before the agent finishes.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Set the prompt text that makes this agent fail.
    pub fn with_fail_marker(mut self, marker: impl Into<String>) -> Self {
        self.fail_marker = marker.into();
        self
    }
}

impl Default for FakeAgent {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AgentAdapter for FakeAgent {
    fn name(&self) -> &str {
        &self.name
    }

    async fn start(&self, request: AgentRequest) -> Result<AgentSessionHandle, HarnessError> {
        let session = AgentSession::new(request.task_id, request.employee_id, &self.name);
        let (tx, rx) = mpsc::unbounded_channel();
        let (stop_tx, mut stop_rx) = oneshot::channel();
        let agent = self.clone();

        tokio::spawn(async move {
            let _ = tx.send(AgentEvent::Started { pid: None });
            let stopped = tokio::select! {
                _ = tokio::time::sleep(agent.delay) => false,
                _ = &mut stop_rx => true,
            };
            if stopped {
                let _ = tx.send(AgentEvent::Finished {
                    exit_code: None,
                    success: false,
                });
                return;
            }

            let _ = tx.send(AgentEvent::Output {
                stream: OutputStream::Stdout,
                line: format!("[fake] started task {}", request.task_id),
            });

            if request.prompt.contains(&agent.fail_marker) {
                let _ = tx.send(AgentEvent::Output {
                    stream: OutputStream::Stderr,
                    line: "[fake] injected failure (fail marker found)".to_owned(),
                });
                let _ = tx.send(AgentEvent::Finished {
                    exit_code: Some(1),
                    success: false,
                });
                return;
            }

            let _ = tx.send(AgentEvent::Output {
                stream: OutputStream::Stdout,
                line: format!("[fake] completed task {}", request.task_id),
            });
            let _ = tx.send(AgentEvent::Finished {
                exit_code: Some(0),
                success: true,
            });
        });

        Ok(AgentSessionHandle {
            session,
            events: rx,
            control: AgentControl::new(stop_tx),
        })
    }
}
