// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_tokens: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.base_url.trim().is_empty() {
            return Err("base URL is required".into());
        }
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err("base URL must start with http:// or https://".into());
        }
        if self.model.trim().is_empty() {
            return Err("model is required".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolCallFunction,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolFunction {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tool {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolFunction,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
}

pub struct Client {
    cfg: Config,
    key: String,
    base: String,
    http: reqwest::Client,
}

impl Client {
    pub fn new(cfg: Config, key: impl Into<String>) -> Result<Self, String> {
        cfg.validate()?;
        let base = cfg.base_url.trim_end_matches('/').to_string();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cfg,
            key: key.into(),
            base,
            http,
        })
    }

    pub async fn complete(
        &self,
        messages: &[Message],
        tools: &[Tool],
    ) -> Result<Response, String> {
        #[derive(Serialize)]
        struct Req<'a> {
            model: &'a str,
            messages: &'a [Message],
            #[serde(skip_serializing_if = "Vec::is_empty")]
            tools: Vec<Tool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            tool_choice: Option<&'static str>,
            #[serde(skip_serializing_if = "is_zero")]
            max_tokens: u32,
        }
        #[derive(Deserialize)]
        struct ApiErr {
            #[serde(default)]
            message: String,
        }
        #[derive(Deserialize)]
        struct MsgOut {
            #[serde(default)]
            content: Option<String>,
            #[serde(default)]
            tool_calls: Vec<ToolCall>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: MsgOut,
        }
        #[derive(Deserialize)]
        struct RespOut {
            #[serde(default)]
            choices: Vec<Choice>,
            #[serde(default)]
            usage: Usage,
            #[serde(default)]
            error: Option<ApiErr>,
        }

        let body = Req {
            model: &self.cfg.model,
            messages,
            tools: tools.to_vec(),
            tool_choice: (!tools.is_empty()).then_some("auto"),
            max_tokens: self.cfg.max_tokens,
        };

        let mut req = self
            .http
            .post(format!("{}/chat/completions", self.base))
            .json(&body);
        if !self.key.is_empty() {
            req = req.bearer_auth(&self.key);
        }
        let resp = req.send().await.map_err(|e| format!("model request: {e}"))?;
        let status = resp.status();
        let raw = resp.bytes().await.map_err(|e| e.to_string())?;
        let parsed: RespOut = serde_json::from_slice(&raw)
            .map_err(|_| format!("model answered {status} with unreadable body"))?;
        if let Some(err) = parsed.error
            && !err.message.is_empty()
        {
            return Err(format!("model: {}", err.message));
        }
        if !status.is_success() {
            return Err(format!("model answered {status}"));
        }
        let Some(choice) = parsed.choices.into_iter().next() else {
            return Err("model returned no choice".into());
        };
        Ok(Response {
            content: choice.message.content.unwrap_or_default(),
            tool_calls: choice.message.tool_calls,
            usage: parsed.usage,
        })
    }

    pub async fn ping(&self) -> Result<String, String> {
        let resp = self
            .complete(
                &[Message {
                    role: "user".into(),
                    content: "Reply with the single word: ready".into(),
                    ..Default::default()
                }],
                &[],
            )
            .await?;
        let ans = resp.content.trim().to_string();
        if ans.is_empty() {
            return Err("model answered with no text".into());
        }
        Ok(ans)
    }
}
