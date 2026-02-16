use serde::{Deserialize, Serialize};

/// Content block within a message - can be text, tool use, or tool result
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageContent {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

/// A message in the conversation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: Vec<MessageContent>,
}

/// Role of the message sender
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
}

/// Response from the LLM
#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub message: Message,
    pub stop_reason: StopReason,
}

/// Reason the LLM stopped generating
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Normal completion
    EndTurn,
    /// LLM wants to use tools
    ToolUse,
    /// Hit token limit
    MaxTokens,
    /// Hit stop sequence
    StopSequence,
}

/// Tool call extracted from LLM response
#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

impl Message {
    /// Create a simple text message
    pub fn text(role: MessageRole, text: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![MessageContent::Text {
                text: text.into(),
            }],
        }
    }

    /// Create a system message
    pub fn system(text: impl Into<String>) -> Self {
        Self::text(MessageRole::System, text)
    }

    /// Create a user message
    pub fn user(text: impl Into<String>) -> Self {
        Self::text(MessageRole::User, text)
    }

    /// Create an assistant message
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::text(MessageRole::Assistant, text)
    }

    /// Extract all text from this message
    pub fn extract_text(&self) -> String {
        self.content
            .iter()
            .filter_map(|c| match c {
                MessageContent::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Extract all tool calls from this message
    pub fn extract_tool_calls(&self) -> Vec<ToolCall> {
        self.content
            .iter()
            .filter_map(|c| match c {
                MessageContent::ToolUse { id, name, input } => Some(ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                }),
                _ => None,
            })
            .collect()
    }

    /// Check if this message contains any tool uses
    pub fn has_tool_use(&self) -> bool {
        self.content
            .iter()
            .any(|c| matches!(c, MessageContent::ToolUse { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_text_constructor() {
        let msg = Message::user("hello");
        assert_eq!(msg.role, MessageRole::User);
        assert_eq!(msg.content.len(), 1);
        match &msg.content[0] {
            MessageContent::Text { text } => assert_eq!(text, "hello"),
            _ => panic!("Expected text content"),
        }
    }

    #[test]
    fn message_extract_text() {
        let msg = Message {
            role: MessageRole::Assistant,
            content: vec![
                MessageContent::Text {
                    text: "Hello".to_string(),
                },
                MessageContent::Text {
                    text: "World".to_string(),
                },
            ],
        };
        assert_eq!(msg.extract_text(), "Hello\nWorld");
    }

    #[test]
    fn message_extract_text_ignores_tool_use() {
        let msg = Message {
            role: MessageRole::Assistant,
            content: vec![
                MessageContent::Text {
                    text: "Let me check".to_string(),
                },
                MessageContent::ToolUse {
                    id: "1".to_string(),
                    name: "search".to_string(),
                    input: serde_json::json!({}),
                },
            ],
        };
        assert_eq!(msg.extract_text(), "Let me check");
    }

    #[test]
    fn message_extract_tool_calls() {
        let msg = Message {
            role: MessageRole::Assistant,
            content: vec![
                MessageContent::Text {
                    text: "Let me search".to_string(),
                },
                MessageContent::ToolUse {
                    id: "call_1".to_string(),
                    name: "search".to_string(),
                    input: serde_json::json!({"query": "restaurants"}),
                },
                MessageContent::ToolUse {
                    id: "call_2".to_string(),
                    name: "memory_recall".to_string(),
                    input: serde_json::json!({"query": "preferences"}),
                },
            ],
        };

        let calls = msg.extract_tool_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "search");
        assert_eq!(calls[1].name, "memory_recall");
    }

    #[test]
    fn message_has_tool_use() {
        let text_only = Message::user("hello");
        assert!(!text_only.has_tool_use());

        let with_tool = Message {
            role: MessageRole::Assistant,
            content: vec![MessageContent::ToolUse {
                id: "1".to_string(),
                name: "test".to_string(),
                input: serde_json::json!({}),
            }],
        };
        assert!(with_tool.has_tool_use());
    }

    #[test]
    fn message_content_serialization() {
        let content = MessageContent::Text {
            text: "hello".to_string(),
        };
        let json = serde_json::to_string(&content).unwrap();
        assert!(json.contains(r#""type":"text"#));
        assert!(json.contains(r#""text":"hello"#));
    }

    #[test]
    fn message_role_serialization() {
        assert_eq!(
            serde_json::to_string(&MessageRole::User).unwrap(),
            r#""user""#
        );
        assert_eq!(
            serde_json::to_string(&MessageRole::Assistant).unwrap(),
            r#""assistant""#
        );
        assert_eq!(
            serde_json::to_string(&MessageRole::System).unwrap(),
            r#""system""#
        );
    }

    #[test]
    fn stop_reason_equality() {
        assert_eq!(StopReason::EndTurn, StopReason::EndTurn);
        assert_eq!(StopReason::ToolUse, StopReason::ToolUse);
        assert_ne!(StopReason::EndTurn, StopReason::ToolUse);
    }
}
