use crate::providers::{MessageContent, ToolCall};
use crate::tools::ToolSpec;
use serde_json::{json, Value};

/// Tool format used by different providers
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFormat {
    /// OpenAI format (used by OpenAI, OpenRouter with GPT models, Groq)
    OpenAI,
    /// Anthropic format (used by Anthropic, OpenRouter with Claude models)
    Anthropic,
}

/// Trait for formatting tools to provider-specific format
pub trait ToolFormatter: Send + Sync {
    /// Convert tool specifications to provider format
    fn format_tools(&self, tools: &[ToolSpec]) -> Vec<Value>;

    /// Parse tool calls from provider response
    fn parse_tool_calls(&self, response: &Value) -> Vec<ToolCall>;

    /// Convert tool results to provider format
    fn format_tool_results(&self, results: &[MessageContent]) -> Value;
}

/// OpenAI-compatible formatter
pub struct OpenAIFormatter;

impl ToolFormatter for OpenAIFormatter {
    fn format_tools(&self, tools: &[ToolSpec]) -> Vec<Value> {
        tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    }
                })
            })
            .collect()
    }

    fn parse_tool_calls(&self, response: &Value) -> Vec<ToolCall> {
        // OpenAI format: response.choices[0].message.tool_calls
        let tool_calls = response
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|choice| choice.get("message"))
            .and_then(|msg| msg.get("tool_calls"))
            .and_then(|tc| tc.as_array());

        let Some(tool_calls) = tool_calls else {
            return Vec::new();
        };

        tool_calls
            .iter()
            .filter_map(|tc| {
                let id = tc.get("id")?.as_str()?.to_string();
                let function = tc.get("function")?;
                let name = function.get("name")?.as_str()?.to_string();
                let arguments = function.get("arguments")?.as_str()?;

                // Parse arguments JSON string
                let input: Value = serde_json::from_str(arguments).ok()?;

                Some(ToolCall { id, name, input })
            })
            .collect()
    }

    fn format_tool_results(&self, _results: &[MessageContent]) -> Value {
        // OpenAI doesn't need special formatting for tool results
        // They go in the message content as tool_result objects
        json!(null)
    }
}

/// Anthropic-compatible formatter
pub struct AnthropicFormatter;

impl ToolFormatter for AnthropicFormatter {
    fn format_tools(&self, tools: &[ToolSpec]) -> Vec<Value> {
        tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.parameters,
                })
            })
            .collect()
    }

    fn parse_tool_calls(&self, response: &Value) -> Vec<ToolCall> {
        // Anthropic format: response.content[{type: "tool_use", ...}]
        let content = response
            .get("content")
            .and_then(|c| c.as_array());

        let Some(content) = content else {
            return Vec::new();
        };

        content
            .iter()
            .filter_map(|block| {
                if block.get("type")?.as_str()? != "tool_use" {
                    return None;
                }

                let id = block.get("id")?.as_str()?.to_string();
                let name = block.get("name")?.as_str()?.to_string();
                let input = block.get("input")?.clone();

                Some(ToolCall { id, name, input })
            })
            .collect()
    }

    fn format_tool_results(&self, _results: &[MessageContent]) -> Value {
        // Anthropic doesn't need special formatting for tool results
        // They go in the content array as tool_result blocks
        json!(null)
    }
}

/// Get the appropriate formatter for a tool format
pub fn get_formatter(format: ToolFormat) -> Box<dyn ToolFormatter> {
    match format {
        ToolFormat::OpenAI => Box::new(OpenAIFormatter),
        ToolFormat::Anthropic => Box::new(AnthropicFormatter),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tool_spec() -> ToolSpec {
        ToolSpec {
            name: "search".to_string(),
            description: "Search for information".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query"
                    }
                },
                "required": ["query"]
            }),
        }
    }

    #[test]
    fn openai_format_tools() {
        let formatter = OpenAIFormatter;
        let specs = vec![sample_tool_spec()];
        let formatted = formatter.format_tools(&specs);

        assert_eq!(formatted.len(), 1);
        assert_eq!(formatted[0]["type"], "function");
        assert_eq!(formatted[0]["function"]["name"], "search");
        assert_eq!(
            formatted[0]["function"]["description"],
            "Search for information"
        );
    }

    #[test]
    fn openai_parse_tool_calls() {
        let formatter = OpenAIFormatter;
        let response = json!({
            "choices": [{
                "message": {
                    "tool_calls": [{
                        "id": "call_123",
                        "type": "function",
                        "function": {
                            "name": "search",
                            "arguments": r#"{"query": "restaurants"}"#
                        }
                    }]
                }
            }]
        });

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_123");
        assert_eq!(calls[0].name, "search");
        assert_eq!(calls[0].input["query"], "restaurants");
    }

    #[test]
    fn openai_parse_empty_response() {
        let formatter = OpenAIFormatter;
        let response = json!({
            "choices": [{
                "message": {
                    "content": "Hello"
                }
            }]
        });

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 0);
    }

    #[test]
    fn openai_parse_malformed_response() {
        let formatter = OpenAIFormatter;
        let response = json!({"error": "something went wrong"});

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 0);
    }

    #[test]
    fn anthropic_format_tools() {
        let formatter = AnthropicFormatter;
        let specs = vec![sample_tool_spec()];
        let formatted = formatter.format_tools(&specs);

        assert_eq!(formatted.len(), 1);
        assert_eq!(formatted[0]["name"], "search");
        assert_eq!(formatted[0]["description"], "Search for information");
        assert!(formatted[0].get("input_schema").is_some());
    }

    #[test]
    fn anthropic_parse_tool_calls() {
        let formatter = AnthropicFormatter;
        let response = json!({
            "content": [{
                "type": "text",
                "text": "Let me search for that"
            }, {
                "type": "tool_use",
                "id": "toolu_123",
                "name": "search",
                "input": {"query": "restaurants"}
            }]
        });

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "toolu_123");
        assert_eq!(calls[0].name, "search");
        assert_eq!(calls[0].input["query"], "restaurants");
    }

    #[test]
    fn anthropic_parse_multiple_tool_calls() {
        let formatter = AnthropicFormatter;
        let response = json!({
            "content": [{
                "type": "tool_use",
                "id": "toolu_1",
                "name": "search",
                "input": {"query": "restaurants"}
            }, {
                "type": "tool_use",
                "id": "toolu_2",
                "name": "memory_recall",
                "input": {"query": "preferences"}
            }]
        });

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "search");
        assert_eq!(calls[1].name, "memory_recall");
    }

    #[test]
    fn anthropic_parse_empty_response() {
        let formatter = AnthropicFormatter;
        let response = json!({
            "content": [{
                "type": "text",
                "text": "Hello"
            }]
        });

        let calls = formatter.parse_tool_calls(&response);
        assert_eq!(calls.len(), 0);
    }

    #[test]
    fn get_formatter_openai() {
        let formatter = get_formatter(ToolFormat::OpenAI);
        let specs = vec![sample_tool_spec()];
        let formatted = formatter.format_tools(&specs);
        assert_eq!(formatted[0]["type"], "function");
    }

    #[test]
    fn get_formatter_anthropic() {
        let formatter = get_formatter(ToolFormat::Anthropic);
        let specs = vec![sample_tool_spec()];
        let formatted = formatter.format_tools(&specs);
        assert!(formatted[0].get("input_schema").is_some());
    }

    #[test]
    fn tool_format_equality() {
        assert_eq!(ToolFormat::OpenAI, ToolFormat::OpenAI);
        assert_eq!(ToolFormat::Anthropic, ToolFormat::Anthropic);
        assert_ne!(ToolFormat::OpenAI, ToolFormat::Anthropic);
    }
}
