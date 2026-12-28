//! Model provider interface and OpenAI-compatible HTTP client.
//!
//! A model generates text. A model provider is not an agent: it has no tools
//! and no execution loop. API keys come from environment variables and are
//! never written to configuration or logs.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use veyqo_core::HarnessError;

/// Default plan text returned by the fake model provider.
const FAKE_PLAN_JSON: &str = r#"{
  "summary": "Fake model plan",
  "tasks": [
    {
      "key": "work",
      "title": "Do the work",
      "description": "Complete the objective.",
      "acceptance_criteria": ["The objective is addressed"],
      "required_capabilities": [],
      "depends_on": [],
      "priority": 1,
      "requires_approval": false
    }
  ]
}"#;

/// A request to generate a model response.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    /// Model name, such as `gpt-4o-mini`.
    pub model: String,
    /// Optional system instruction.
    pub system: Option<String>,
    /// User prompt text.
    pub prompt: String,
    /// Sampling temperature, if supported by the provider.
    pub temperature: Option<f32>,
    /// Output token limit, if supported by the provider.
    pub max_tokens: Option<u32>,
    /// Ask the provider to return a JSON object.
    pub json_response: bool,
}

/// Token usage reported by a provider.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModelUsage {
    /// Input tokens, if reported.
    pub prompt_tokens: Option<u64>,
    /// Output tokens, if reported.
    pub completion_tokens: Option<u64>,
    /// Total tokens, if reported.
    pub total_tokens: Option<u64>,
}

/// One generated model response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelResponse {
    /// Generated text.
    pub text: String,
    /// Model name reported by the provider.
    pub model: String,
    /// Token usage, if the provider reports it.
    pub usage: Option<ModelUsage>,
}

/// A source of model responses.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Provider name used in errors and logs.
    fn name(&self) -> &str;

    /// Generate one response.
    async fn generate(&self, request: ModelRequest) -> Result<ModelResponse, HarnessError>;
}

/// Deterministic provider for tests and offline runs.
#[derive(Debug, Clone)]
pub struct FakeModelProvider {
    reply: String,
}

impl FakeModelProvider {
    /// Create a fake provider that always returns `reply`.
    pub fn new(reply: impl Into<String>) -> Self {
        Self {
            reply: reply.into(),
        }
    }
}

impl Default for FakeModelProvider {
    fn default() -> Self {
        Self::new(FAKE_PLAN_JSON)
    }
}

#[async_trait]
impl ModelProvider for FakeModelProvider {
    fn name(&self) -> &str {
        "fake"
    }

    async fn generate(&self, request: ModelRequest) -> Result<ModelResponse, HarnessError> {
        Ok(ModelResponse {
            text: self.reply.clone(),
            model: request.model,
            usage: None,
        })
    }
}

/// Client for any OpenAI-compatible chat completions API.
#[derive(Debug, Clone)]
pub struct OpenAiProvider {
    name: String,
    base_url: String,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl OpenAiProvider {
    /// Create a provider for a base URL such as `https://api.openai.com/v1`.
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        api_key: Option<String>,
    ) -> Result<Self, HarnessError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|error| HarnessError::Model(format!("cannot build HTTP client: {error}")))?;
        Ok(Self {
            name: name.into(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key,
            client,
        })
    }
}

#[derive(Debug, Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
}

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: &'static str,
    content: String,
}

#[derive(Debug, Serialize)]
struct ResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    model: Option<String>,
    choices: Vec<ChatChoice>,
    usage: Option<ChatUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    total_tokens: Option<u64>,
}

#[async_trait]
impl ModelProvider for OpenAiProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn generate(&self, request: ModelRequest) -> Result<ModelResponse, HarnessError> {
        let mut messages = Vec::new();
        if let Some(system) = request.system {
            messages.push(ChatMessage {
                role: "system",
                content: system,
            });
        }
        messages.push(ChatMessage {
            role: "user",
            content: request.prompt,
        });

        let body = ChatRequest {
            model: request.model,
            messages,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
            response_format: request.json_response.then_some(ResponseFormat {
                kind: "json_object",
            }),
        };

        let url = format!("{}/chat/completions", self.base_url);
        let mut builder = self.client.post(&url).json(&body);
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let response = builder.send().await.map_err(|error| {
            HarnessError::Model(format!("{}: request failed: {error}", self.name))
        })?;

        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            let text: String = text.chars().take(500).collect();
            return Err(HarnessError::Model(format!(
                "{}: HTTP {}: {}",
                self.name,
                status.as_u16(),
                text.trim()
            )));
        }

        let parsed: ChatResponse = response.json().await.map_err(|error| {
            HarnessError::Model(format!("{}: invalid response: {error}", self.name))
        })?;
        let Some(choice) = parsed.choices.into_iter().next() else {
            return Err(HarnessError::Model(format!(
                "{}: response has no choices",
                self.name
            )));
        };
        let text = choice.message.content.unwrap_or_default();

        Ok(ModelResponse {
            text,
            model: parsed.model.unwrap_or_else(|| "unknown".to_owned()),
            usage: parsed.usage.map(|usage| ModelUsage {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                total_tokens: usage.total_tokens,
            }),
        })
    }
}

/// Environment variables that hold the API key for a provider.
///
/// The harness checks these names for `provider_for` and `veyqo doctor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderEnv {
    /// Environment variable names to check, in order.
    pub key_vars: &'static [&'static str],
    /// True when the key is optional.
    pub optional: bool,
}

fn lookup_env(vars: &[&str]) -> Option<String> {
    vars.iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|value| !value.trim().is_empty())
}

/// Return the API key environment variables for a provider name.
pub fn provider_env(provider: &str) -> ProviderEnv {
    match provider.trim().to_ascii_lowercase().as_str() {
        "fake" | "ollama" => ProviderEnv {
            key_vars: &[],
            optional: true,
        },
        "openai" => ProviderEnv {
            key_vars: &["VEYQO_OPENAI_API_KEY", "OPENAI_API_KEY"],
            optional: false,
        },
        "openrouter" => ProviderEnv {
            key_vars: &["VEYQO_OPENROUTER_API_KEY", "OPENROUTER_API_KEY"],
            optional: false,
        },
        _ => ProviderEnv {
            key_vars: &["VEYQO_MODEL_API_KEY"],
            optional: true,
        },
    }
}

/// Build a model provider from configuration values.
///
/// Supported providers: `fake`, `openai`, `openrouter`, `ollama`, and
/// `openai-compatible` (any OpenAI-compatible endpoint with a base URL).
/// The model name is sent with each [`ModelProvider::generate`] request.
pub fn provider_for(
    provider: &str,
    base_url: Option<&str>,
) -> Result<Box<dyn ModelProvider>, HarnessError> {
    let name = provider.trim().to_ascii_lowercase();
    match name.as_str() {
        "fake" => Ok(Box::new(FakeModelProvider::new(FAKE_PLAN_JSON))),
        "openai" | "openrouter" | "ollama" | "openai-compatible" | "custom" => {
            let default_base = match name.as_str() {
                "openai" => "https://api.openai.com/v1",
                "openrouter" => "https://openrouter.ai/api/v1",
                "ollama" => "http://localhost:11434/v1",
                _ => "",
            };
            let base = base_url
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(default_base);
            if base.is_empty() {
                return Err(HarnessError::Config(format!(
                    "boss.base_url is required for provider {provider:?}"
                )));
            }

            let env = provider_env(&name);
            let key = lookup_env(env.key_vars);
            if key.is_none() && !env.optional {
                return Err(HarnessError::Config(format!(
                    "model provider {provider:?} needs one of these environment variables: {}",
                    env.key_vars.join(", ")
                )));
            }

            let provider = OpenAiProvider::new(name.as_str(), base, key)?;
            Ok(Box::new(provider))
        }
        other => Err(HarnessError::Config(format!(
            "unknown model provider {other:?}; use fake, openai, openrouter, ollama, or openai-compatible"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 1024];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let count = socket.read(&mut chunk).await.unwrap_or(0);
                if count == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..count]);
                if header_end.is_none()
                    && let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&buffer[..pos]).to_ascii_lowercase();
                    for line in headers.lines() {
                        if let Some(value) = line.strip_prefix("content-length:") {
                            content_length = value.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && buffer.len() >= end + content_length
                {
                    break;
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buffer).into_owned());
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        });
        (format!("http://{addr}/v1"), rx)
    }

    fn request() -> ModelRequest {
        ModelRequest {
            model: "test-model".to_owned(),
            system: Some("be brief".to_owned()),
            prompt: "hello".to_owned(),
            temperature: None,
            max_tokens: Some(64),
            json_response: true,
        }
    }

    #[tokio::test]
    async fn openai_provider_parses_a_response() {
        let (base_url, rx) = spawn_mock(
            "200 OK",
            r#"{"model":"test-model","choices":[{"message":{"role":"assistant","content":"hi there"}}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#,
        )
        .await;

        let provider =
            OpenAiProvider::new("mock", base_url, Some("secret".to_owned())).expect("provider");
        let response = provider.generate(request()).await.expect("response");
        assert_eq!(response.text, "hi there");
        assert_eq!(response.model, "test-model");
        assert_eq!(response.usage.expect("usage").total_tokens, Some(5));

        let raw = rx.await.expect("request captured");
        assert!(raw.starts_with("POST /v1/chat/completions"));
        assert!(
            raw.to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
        assert!(raw.contains("test-model"));
        assert!(raw.contains("json_object"));
        assert!(raw.contains("hello"));
    }

    #[tokio::test]
    async fn openai_provider_reports_http_errors() {
        let (base_url, _rx) = spawn_mock("401 Unauthorized", r#"{"error":"bad key"}"#).await;
        let provider = OpenAiProvider::new("mock", base_url, None).expect("provider");
        let err = provider.generate(request()).await.expect_err("error");
        assert!(matches!(err, HarnessError::Model(_)));
        assert!(err.to_string().contains("401"));
    }

    #[tokio::test]
    async fn fake_provider_returns_configured_text() {
        let provider = FakeModelProvider::new("planned");
        let response = provider.generate(request()).await.expect("response");
        assert_eq!(response.text, "planned");
        assert_eq!(response.model, "test-model");
    }

    #[test]
    fn unknown_provider_is_rejected() {
        assert!(provider_for("nope", None).is_err());
        assert!(provider_for("openai-compatible", None).is_err());
    }
}
