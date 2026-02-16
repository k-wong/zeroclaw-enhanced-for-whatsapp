use crate::providers::tool_formats::{get_formatter, ToolFormat};
use crate::providers::traits::Provider;
use crate::providers::{
    ChatResponse as AgenticChatResponse, Message as AgenticMessage, MessageContent, MessageRole,
    StopReason,
};
use crate::tools::ToolSpec;
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct OpenRouterProvider {
    api_key: Option<String>,
    client: Client,
}

// Internal request/response types for OpenRouter API
#[derive(Debug, Serialize)]
struct ApiChatRequest {
    model: String,
    messages: Vec<ApiMessage>,
    temperature: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<String>,
}

#[derive(Debug, Serialize)]
struct ApiMessage {
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ApiToolCallRequest>>,
}

#[derive(Debug, Serialize)]
struct ApiToolCallRequest {
    id: String,
    #[serde(rename = "type")]
    call_type: String,
    function: ApiFunctionRequest,
}

#[derive(Debug, Serialize)]
struct ApiFunctionRequest {
    name: String,
    arguments: String,
}

#[derive(Debug, Deserialize)]
struct ApiChatResponse {
    choices: Vec<ApiChoice>,
    #[serde(default)]
    usage: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ApiChoice {
    message: ApiResponseMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiResponseMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ApiToolCall>>,
}

#[derive(Debug, Deserialize)]
struct ApiToolCall {
    id: String,
    #[serde(rename = "type")]
    call_type: String,
    function: ApiFunction,
}

#[derive(Debug, Deserialize)]
struct ApiFunction {
    name: String,
    arguments: String,
}

impl OpenRouterProvider {
    pub fn new(api_key: Option<&str>) -> Self {
        Self {
            api_key: api_key.map(ToString::to_string),
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(120))
                .connect_timeout(std::time::Duration::from_secs(10))
                .build()
                .unwrap_or_else(|_| Client::new()),
        }
    }

    /// Detect tool format based on model name
    /// NOTE: OpenRouter is a proxy that ALWAYS uses OpenAI format,
    /// regardless of the underlying model (even for Claude!)
    fn detect_format(_model: &str) -> ToolFormat {
        // OpenRouter always wants OpenAI format for tool specs
        ToolFormat::OpenAI
    }

    /// Convert agentic messages to API messages
    fn convert_messages_to_api(messages: &[AgenticMessage]) -> Vec<ApiMessage> {
        let mut api_messages = Vec::new();

        for msg in messages {
            let role = match msg.role {
                MessageRole::System => "system",
                MessageRole::User => "user",
                MessageRole::Assistant => "assistant",
            };

            // Check if message contains tool results
            let has_tool_results = msg
                .content
                .iter()
                .any(|c| matches!(c, MessageContent::ToolResult { .. }));

            if has_tool_results {
                // Tool results need to be sent as separate messages with role="tool"
                for content in &msg.content {
                    if let MessageContent::ToolResult {
                        tool_use_id,
                        content: result_content,
                        ..
                    } = content
                    {
                        api_messages.push(ApiMessage {
                            role: "tool".to_string(),
                            content: Some(result_content.clone()),
                            tool_call_id: Some(tool_use_id.clone()),
                            tool_calls: None,
                        });
                    }
                }
            } else {
                // Regular message - extract text and tool calls
                let text = msg.extract_text();
                let tool_calls: Vec<_> = msg
                    .content
                    .iter()
                    .filter_map(|c| {
                        if let MessageContent::ToolUse { id, name, input } = c {
                            Some(ApiToolCallRequest {
                                id: id.clone(),
                                call_type: "function".to_string(),
                                function: ApiFunctionRequest {
                                    name: name.clone(),
                                    arguments: serde_json::to_string(input).unwrap_or_default(),
                                },
                            })
                        } else {
                            None
                        }
                    })
                    .collect();

                api_messages.push(ApiMessage {
                    role: role.to_string(),
                    content: if text.is_empty() { None } else { Some(text) },
                    tool_call_id: None,
                    tool_calls: if tool_calls.is_empty() {
                        None
                    } else {
                        Some(tool_calls)
                    },
                });
            }
        }

        api_messages
    }

    /// Parse finish_reason to StopReason
    fn parse_stop_reason(finish_reason: Option<&str>, has_tool_calls: bool) -> StopReason {
        if has_tool_calls {
            return StopReason::ToolUse;
        }

        match finish_reason {
            Some("stop") | Some("end_turn") | None => StopReason::EndTurn,
            Some("length") | Some("max_tokens") => StopReason::MaxTokens,
            Some("tool_calls") | Some("function_call") => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        }
    }
}

#[async_trait]
impl Provider for OpenRouterProvider {
    async fn chat_with_system(
        &self,
        system_prompt: Option<&str>,
        message: &str,
        model: &str,
        temperature: f64,
    ) -> anyhow::Result<String> {
        let api_key = self.api_key.as_ref()
            .ok_or_else(|| anyhow::anyhow!("OpenRouter API key not set. Run `zeroclaw onboard` or set OPENROUTER_API_KEY env var."))?;

        let mut messages = Vec::new();

        if let Some(sys) = system_prompt {
            messages.push(ApiMessage {
                role: "system".to_string(),
                content: Some(sys.to_string()),
                tool_call_id: None,
                tool_calls: None,
            });
        }

        messages.push(ApiMessage {
            role: "user".to_string(),
            content: Some(message.to_string()),
            tool_call_id: None,
            tool_calls: None,
        });

        let request = ApiChatRequest {
            model: model.to_string(),
            messages,
            temperature,
            max_tokens: Some(2048),  // Limit output to reduce costs
            tools: None,
            tool_choice: None,
        };

        let response = self
            .client
            .post("https://openrouter.ai/api/v1/chat/completions")
            .header("Authorization", format!("Bearer {api_key}"))
            .header(
                "HTTP-Referer",
                "https://github.com/theonlyhennygod/zeroclaw",
            )
            .header("X-Title", "ZeroClaw")
            .json(&request)
            .send()
            .await?;

        if !response.status().is_success() {
            let error = response.text().await?;
            anyhow::bail!("OpenRouter API error: {error}");
        }

        let chat_response: ApiChatResponse = response.json().await?;

        chat_response
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| anyhow::anyhow!("No response from OpenRouter"))
    }

    async fn chat_with_tools(
        &self,
        messages: &[AgenticMessage],
        tools: &[ToolSpec],
        model: &str,
        temperature: f64,
    ) -> anyhow::Result<AgenticChatResponse> {
        let api_key = self.api_key.as_ref()
            .ok_or_else(|| anyhow::anyhow!("OpenRouter API key not set. Run `zeroclaw onboard` or set OPENROUTER_API_KEY env var."))?;

        // Detect format and get formatter
        let format = Self::detect_format(model);
        let formatter = get_formatter(format);

        // Format tools for the provider
        let formatted_tools = formatter.format_tools(tools);

        tracing::info!(
            "OpenRouter: Sending request with {} tools, model={}, format={:?}",
            tools.len(),
            model,
            format
        );
        for tool in tools {
            tracing::debug!("  Tool spec: {} - {}", tool.name, tool.description);
        }

        // Convert messages
        let api_messages = Self::convert_messages_to_api(messages);

        let request = ApiChatRequest {
            model: model.to_string(),
            messages: api_messages,
            temperature,
            max_tokens: Some(2048),  // Limit output to reduce costs
            tools: Some(formatted_tools),
            tool_choice: Some("auto".to_string()),
        };

        // DEBUG: Log the full request being sent to OpenRouter
        tracing::debug!("OpenRouter REQUEST:\n{}", serde_json::to_string_pretty(&request).unwrap_or_else(|_| "failed to serialize".to_string()));

        // Send request
        let response = self
            .client
            .post("https://openrouter.ai/api/v1/chat/completions")
            .header("Authorization", format!("Bearer {api_key}"))
            .header(
                "HTTP-Referer",
                "https://github.com/theonlyhennygod/zeroclaw",
            )
            .header("X-Title", "ZeroClaw")
            .json(&request)
            .send()
            .await?;

        if !response.status().is_success() {
            let error = response.text().await?;
            anyhow::bail!("OpenRouter API error: {error}");
        }

        // Parse response as JSON Value for tool call parsing
        let response_json: Value = response.json().await?;

        // DEBUG: Dump full response to understand structure
        tracing::warn!("========== OPENROUTER RESPONSE ==========");
        tracing::warn!("{}", serde_json::to_string_pretty(&response_json).unwrap_or_else(|_| "failed to serialize".to_string()));
        tracing::warn!("=========================================");

        // Try parsing with OpenAI formatter first (OpenRouter's standard format)
        let openai_formatter = get_formatter(ToolFormat::OpenAI);
        let mut tool_calls = openai_formatter.parse_tool_calls(&response_json);

        // If that fails, try Anthropic formatter as fallback
        if tool_calls.is_empty() {
            tracing::debug!("OpenAI formatter found 0 tools, trying Anthropic formatter...");
            let anthropic_formatter = get_formatter(ToolFormat::Anthropic);
            tool_calls = anthropic_formatter.parse_tool_calls(&response_json);
            if !tool_calls.is_empty() {
                tracing::info!("Anthropic formatter found {} tools!", tool_calls.len());
            }
        }

        tracing::info!("OpenRouter: Response received, found {} tool calls", tool_calls.len());
        if tool_calls.is_empty() {
            tracing::warn!("OpenRouter: LLM returned NO tool calls despite having tools available!");
            if let Some(choices) = response_json.get("choices").and_then(|c| c.as_array()) {
                if let Some(first_choice) = choices.first() {
                    if let Some(finish_reason) = first_choice.get("finish_reason") {
                        tracing::warn!("  finish_reason: {:?}", finish_reason);
                    }
                    if let Some(msg) = first_choice.get("message") {
                        if let Some(content) = msg.get("content").and_then(|c| c.as_str()) {
                            if content.len() < 200 {
                                tracing::debug!("  Response content: {}", content);
                            } else {
                                tracing::debug!("  Response content: {}...", &content[..200]);
                            }
                        }
                    }
                }
            }
        }

        // Extract text and metadata
        let api_response: ApiChatResponse = serde_json::from_value(response_json)?;
        let choice = api_response
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("No response from OpenRouter"))?;

        // Build response message content
        let mut content_blocks = Vec::new();

        // Add text if present
        if let Some(text) = choice.message.content {
            if !text.is_empty() {
                content_blocks.push(MessageContent::Text { text });
            }
        }

        // Add tool calls
        for call in tool_calls {
            content_blocks.push(MessageContent::ToolUse {
                id: call.id,
                name: call.name,
                input: call.input,
            });
        }

        // If no content at all, add empty text
        if content_blocks.is_empty() {
            content_blocks.push(MessageContent::Text {
                text: String::new(),
            });
        }

        // Determine stop reason
        let has_tool_calls = content_blocks
            .iter()
            .any(|c| matches!(c, MessageContent::ToolUse { .. }));
        let stop_reason =
            Self::parse_stop_reason(choice.finish_reason.as_deref(), has_tool_calls);

        Ok(AgenticChatResponse {
            message: AgenticMessage {
                role: MessageRole::Assistant,
                content: content_blocks,
            },
            stop_reason,
        })
    }

    fn supports_tools(&self) -> bool {
        true
    }
}
