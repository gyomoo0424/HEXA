mod anthropic;
mod gemini;
mod openai;
use crate::{
    package::{Model, Package, Provider},
    tools::Definition,
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use reqwest::{Client, RequestBuilder, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ToolReply {
    pub call: Call,
    pub result: Value,
    pub error: bool,
}
#[derive(Clone)]
pub enum Message {
    Prompt(String),
    Reply(Value),
    Results(Vec<ToolReply>),
}
pub struct Turn {
    pub calls: Vec<Call>,
    pub text: String,
    pub usage: Value,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub model: Value,
    pub id: Value,
    pub reason: Value,
    pub accepted: bool,
}
pub struct Packet {
    pub status: u16,
    pub body: Vec<u8>,
    pub credential_redacted: bool,
}
pub trait Wire: Send + Sync {
    fn version(&self) -> &'static str;
    fn endpoint(&self, m: &Model) -> String;
    fn auth(&self, req: RequestBuilder, key: &str) -> RequestBuilder;
    fn request(&self, m: &Model, history: &[Message], tools: &[Definition]) -> Value;
    fn parse(&self, v: &Value) -> Result<Turn>;
}
#[async_trait]
pub trait Adapter: Send {
    fn version(&self) -> &str;
    fn request(&self, h: &[Message], tools: &[Definition]) -> Value;
    async fn send(&mut self, body: &Value) -> Result<Packet>;
    fn parse(&self, v: &Value) -> Result<Turn>;
}
/// Provider counters are normalized independently of response-content parsing.
pub fn reported_usage(provider: Provider, v: &Value) -> (&Value, Option<u64>, Option<u64>) {
    let u = if provider == Provider::Gemini {
        &v["usageMetadata"]
    } else {
        &v["usage"]
    };
    let count = |k: &str| u[k].as_u64();
    let extra = |k: &str| {
        if u.get(k).is_none() {
            Some(0)
        } else {
            count(k)
        }
    };
    let (i, o) = match provider {
        Provider::Openai => (count("input_tokens"), count("output_tokens")),
        Provider::Mock => (count("input"), count("output")),
        Provider::Anthropic => (
            count("input_tokens")
                .and_then(|v| v.checked_add(extra("cache_read_input_tokens")?))
                .and_then(|v| v.checked_add(extra("cache_creation_input_tokens")?)),
            count("output_tokens"),
        ),
        Provider::Gemini => {
            let input = count("promptTokenCount")
                .and_then(|v| v.checked_add(extra("toolUsePromptTokenCount")?));
            let split = count("candidatesTokenCount")
                .and_then(|v| v.checked_add(extra("thoughtsTokenCount")?));
            let residual = count("totalTokenCount")
                .zip(input)
                .and_then(|(t, i)| t.checked_sub(i));
            let output = match (split, residual) {
                (Some(a), Some(b)) if a != b => None,
                (Some(a), _) => Some(a),
                (None, o)
                    if u.get("candidatesTokenCount").is_none()
                        && u.get("thoughtsTokenCount").is_none() =>
                {
                    o
                }
                _ => None,
            };
            (input, output)
        }
    };
    (u, i, o)
}
pub fn credential(m: &Model) -> Result<String> {
    let name = m.api_key_env.as_deref().context("missing api_key_env")?;
    let value = std::env::var(name)
        .with_context(|| format!("credential environment variable {name} is unset"))?;
    ensure!(
        !value.trim().is_empty(),
        "credential environment variable {name} is empty"
    );
    Ok(value)
}
pub fn selected_credential(m: &Model, session: Option<&str>) -> Result<String> {
    if let Some(value) = session {
        ensure!(!value.trim().is_empty(), "empty session credential");
        return Ok(value.to_owned());
    }
    credential(m)
}
pub fn client(p: &Package) -> Result<Box<dyn Adapter>> {
    client_with_key(p, None)
}
pub fn client_with_key(p: &Package, key: Option<&str>) -> Result<Box<dyn Adapter>> {
    if p.model.provider == Provider::Mock {
        return Ok(Box::new(MockAdapter {
            model: p.model.clone(),
            script: p.script.clone().into(),
        }));
    }
    let wire = native_wire(p.model.provider)?;
    let http = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .build()?;
    let endpoint = wire.endpoint(&p.model);
    Ok(Box::new(Rest {
        wire,
        http,
        endpoint,
        model: p.model.clone(),
        key: selected_credential(&p.model, key)?,
    }))
}
#[cfg(test)]
pub(crate) struct Loopback {
    pub use_registered_workspace: bool,
    pub address: std::net::SocketAddr,
    pub key: String,
}
#[cfg(test)]
impl Loopback {
    pub fn client(&self, m: &Model, session: Option<&str>) -> Result<Box<dyn Adapter>> {
        ensure!(
            self.address.ip().is_loopback(),
            "fixture server must be loopback"
        );
        let wire = native_wire(m.provider)?;
        let path = reqwest::Url::parse(&wire.endpoint(m))?.path().to_owned();
        Ok(Box::new(Rest {
            wire,
            http: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .retry(reqwest::retry::never())
                .build()?,
            endpoint: format!("http://{}{path}", self.address),
            model: m.clone(),
            key: selected_credential(m, session.or(Some(&self.key)))?,
        }))
    }
}
fn native_wire(provider: Provider) -> Result<Box<dyn Wire>> {
    Ok(match provider {
        Provider::Openai => Box::new(openai::OpenAIAdapter),
        Provider::Anthropic => Box::new(anthropic::AnthropicAdapter),
        Provider::Gemini => Box::new(gemini::GeminiAdapter),
        Provider::Mock => anyhow::bail!("replay has no native REST format"),
    })
}
struct Rest {
    wire: Box<dyn Wire>,
    http: Client,
    endpoint: String,
    model: Model,
    key: String,
}
#[async_trait]
impl Adapter for Rest {
    fn version(&self) -> &str {
        self.wire.version()
    }
    fn request(&self, h: &[Message], tools: &[Definition]) -> Value {
        self.wire.request(&self.model, h, tools)
    }
    async fn send(&mut self, body: &Value) -> Result<Packet> {
        let mut r = self
            .wire
            .auth(self.http.post(&self.endpoint), &self.key)
            .json(body)
            .send()
            .await
            .context("provider HTTP request failed")?;
        let status = r.status().as_u16();
        let mut bytes = Vec::new();
        while let Some(chunk) = r.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= crate::storage::PACKAGE_BYTES,
                "HTTP response exceeds transport limit"
            );
            bytes.extend_from_slice(&chunk);
        }
        // An error body may contain arbitrary bytes. Redact before writing any evidence.
        let needle = self.key.as_bytes();
        let mut redacted = Vec::new();
        let mut tail = bytes.as_slice();
        while let Some(i) = tail.windows(needle.len()).position(|w| w == needle) {
            redacted.extend_from_slice(&tail[..i]);
            redacted.extend_from_slice(b"[REDACTED]");
            tail = &tail[i + needle.len()..];
        }
        let credential_redacted = !redacted.is_empty();
        if credential_redacted {
            redacted.extend_from_slice(tail);
            bytes = redacted;
        }
        Ok(Packet {
            status,
            body: bytes,
            credential_redacted,
        })
    }
    fn parse(&self, v: &Value) -> Result<Turn> {
        self.wire.parse(v)
    }
}
fn required(v: &Value, k: &str) -> Result<String> {
    Ok(v[k]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("missing provider field {k}"))?
        .to_string())
}
pub fn validate_calls(calls: &[Call]) -> Result<()> {
    let mut ids = BTreeSet::new();
    for c in calls {
        ensure!(
            !c.name.is_empty() && !c.id.is_empty() && ids.insert(&c.id),
            "empty or repeated tool call id/name"
        );
    }
    Ok(())
}
pub(crate) fn image(v: &Value) -> Option<(&str, &str)> {
    Some((v["mime"].as_str()?, v["base64"].as_str()?))
}
struct MockAdapter {
    model: Model,
    script: std::collections::VecDeque<Value>,
}
#[async_trait]
impl Adapter for MockAdapter {
    fn version(&self) -> &str {
        "replay/1"
    }
    fn request(&self, h: &[Message], tools: &[Definition]) -> Value {
        let history: Vec<_> = h
            .iter()
            .map(|m| match m {
                Message::Prompt(s) => json!({"user":s}),
                Message::Reply(v) => json!({"assistant":v}),
                Message::Results(r) => json!({"tools":r}),
            })
            .collect();
        json!({"model":self.model.model_id,"history":history,"tools":tools,"max_output_tokens":self.model.max_output_tokens})
    }
    async fn send(&mut self, _: &Value) -> Result<Packet> {
        let v = self
            .script
            .pop_front()
            .context("mock response sequence exhausted")?;
        if let Some(ms) = v["delay_ms"].as_u64() {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        Ok(Packet {
            status: v["http_status"].as_u64().unwrap_or(200) as u16,
            body: serde_json::to_vec(&v)?,
            credential_redacted: false,
        })
    }
    fn parse(&self, v: &Value) -> Result<Turn> {
        let usage = &v["usage"];
        Ok(Turn {
            calls: serde_json::from_value(v.get("calls").cloned().unwrap_or(json!([])))?,
            text: v["text"].as_str().unwrap_or("").into(),
            usage: usage.clone(),
            input: usage["input"].as_u64(),
            output: usage["output"].as_u64(),
            model: json!(self.model.model_id),
            id: v["id"].clone(),
            reason: v["reason"].clone(),
            accepted: true,
        })
    }
}
#[cfg(test)]
mod tests;
