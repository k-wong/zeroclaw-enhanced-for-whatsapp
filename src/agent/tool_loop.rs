use crate::providers::{ChatResponse, Message, MessageRole, Provider, StopReason};
use crate::tools::{ToolExecutor, ToolSpec};
use std::sync::Arc;

/// Tool-aware agent that handles iterative tool calling
pub struct ToolAwareAgent {
    provider: Arc<dyn Provider>,
    executor: ToolExecutor,
    max_iterations: usize,
}

impl ToolAwareAgent {
    /// Create a new tool-aware agent
    pub fn new(provider: Arc<dyn Provider>, executor: ToolExecutor, max_iterations: usize) -> Self {
        Self {
            provider,
            executor,
            max_iterations,
        }
    }

    /// Run the agent with a user message
    pub async fn run(
        &self,
        user_message: &str,
        system_prompt: &str,
        model: &str,
        temperature: f64,
    ) -> anyhow::Result<String> {
        // Check if provider supports tools
        if !self.provider.supports_tools() {
            // Fall back to simple chat
            return self
                .provider
                .chat_with_system(Some(system_prompt), user_message, model, temperature)
                .await;
        }

        // Build initial messages
        let mut messages = vec![
            Message::system(system_prompt),
            Message::user(user_message),
        ];

        let tool_specs = self.executor.get_tool_specs();

        tracing::info!("Starting tool loop with {} tools available", tool_specs.len());
        for spec in tool_specs {
            tracing::debug!("  Tool: {} - {}", spec.name, spec.description);
        }

        // Agentic loop - iterate until LLM stops requesting tools
        for iteration in 0..self.max_iterations {
            tracing::info!(
                iteration,
                "Tool loop iteration {}/{}",
                iteration + 1,
                self.max_iterations
            );

            // Call LLM with tools
            let response = self
                .provider
                .chat_with_tools(&messages, tool_specs, model, temperature)
                .await?;

            // Add assistant message to history
            messages.push(response.message.clone());

            match response.stop_reason {
                StopReason::EndTurn => {
                    // LLM finished - extract and return final text
                    let final_text = response.message.extract_text();
                    tracing::warn!(
                        "Tool loop completed with EndTurn after {} iterations - LLM chose NOT to call any tools. Response length: {} chars",
                        iteration + 1,
                        final_text.len()
                    );
                    if final_text.len() < 200 {
                        tracing::debug!("Response preview: {}", final_text);
                    }
                    return Ok(final_text);
                }

                StopReason::ToolUse => {
                    // Extract tool calls from response
                    let tool_calls = response.message.extract_tool_calls();

                    if tool_calls.is_empty() {
                        // No tool calls despite stop_reason - treat as end
                        tracing::warn!("ToolUse stop reason but no tool calls found");
                        return Ok(response.message.extract_text());
                    }

                    tracing::info!(
                        tool_count = tool_calls.len(),
                        "Executing {} tool call(s)",
                        tool_calls.len()
                    );
                    for call in &tool_calls {
                        tracing::info!("  - Tool call: {} (id: {})", call.name, call.id);
                    }

                    // Execute tools (in parallel)
                    let results = self.executor.execute_tools(tool_calls).await;

                    // Convert results to message contents
                    let tool_result_contents = ToolExecutor::results_to_message_contents(&results);

                    // Add tool results to conversation
                    messages.push(Message {
                        role: MessageRole::User, // Tool results come from "user"
                        content: tool_result_contents,
                    });

                    // Continue loop - LLM will see tool results and respond
                }

                StopReason::MaxTokens => {
                    let text = response.message.extract_text();
                    tracing::warn!("Tool loop hit max tokens");
                    return Ok(format!("{text}\n\n[Response truncated - max tokens reached]"));
                }

                StopReason::StopSequence => {
                    tracing::debug!("Tool loop completed with stop sequence");
                    return Ok(response.message.extract_text());
                }
            }
        }

        // Max iterations reached
        Err(anyhow::anyhow!(
            "Tool loop exceeded maximum iterations ({})",
            self.max_iterations
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{MessageContent, StopReason};
    use crate::security::SecurityPolicy;
    use crate::tools::{Tool, ToolResult, ToolSpec};
    use async_trait::async_trait;
    use serde_json::json;

    // Mock provider for testing
    struct MockProvider {
        responses: Vec<ChatResponse>,
        call_count: std::sync::atomic::AtomicUsize,
    }

    impl MockProvider {
        fn new(responses: Vec<ChatResponse>) -> Self {
            Self {
                responses,
                call_count: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl Provider for MockProvider {
        async fn chat_with_system(
            &self,
            _system_prompt: Option<&str>,
            message: &str,
            _model: &str,
            _temperature: f64,
        ) -> anyhow::Result<String> {
            Ok(format!("Echo: {message}"))
        }

        async fn chat_with_tools(
            &self,
            _messages: &[Message],
            _tools: &[ToolSpec],
            _model: &str,
            _temperature: f64,
        ) -> anyhow::Result<ChatResponse> {
            let idx = self
                .call_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if idx < self.responses.len() {
                Ok(self.responses[idx].clone())
            } else {
                // Default: return end turn
                Ok(ChatResponse {
                    message: Message::assistant("Done"),
                    stop_reason: StopReason::EndTurn,
                })
            }
        }

        fn supports_tools(&self) -> bool {
            true
        }
    }

    // Mock tool
    struct MockTool {
        name: String,
        response: String,
    }

    #[async_trait]
    impl Tool for MockTool {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            "Mock tool"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {}})
        }

        async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<ToolResult> {
            Ok(ToolResult {
                success: true,
                output: self.response.clone(),
                error: None,
            })
        }
    }

    #[tokio::test]
    async fn agent_simple_response_no_tools() {
        let provider = Arc::new(MockProvider::new(vec![ChatResponse {
            message: Message::assistant("Hello!"),
            stop_reason: StopReason::EndTurn,
        }]));

        let security = Arc::new(SecurityPolicy::default());
        let executor = ToolExecutor::new(vec![], security);

        let agent = ToolAwareAgent::new(provider, executor, 10);

        let result = agent.run("Hi", "You are helpful", "test", 0.7).await.unwrap();
        assert_eq!(result, "Hello!");
    }

    #[tokio::test]
    async fn agent_executes_tool_and_responds() {
        let responses = vec![
            // First response: request tool
            ChatResponse {
                message: Message {
                    role: MessageRole::Assistant,
                    content: vec![MessageContent::ToolUse {
                        id: "call_1".to_string(),
                        name: "search".to_string(),
                        input: json!({"query": "test"}),
                    }],
                },
                stop_reason: StopReason::ToolUse,
            },
            // Second response: final answer
            ChatResponse {
                message: Message::assistant("Based on the search, the answer is 42."),
                stop_reason: StopReason::EndTurn,
            },
        ];

        let provider = Arc::new(MockProvider::new(responses));

        let security = Arc::new(SecurityPolicy::default());
        let tools: Vec<Box<dyn Tool>> = vec![Box::new(MockTool {
            name: "search".to_string(),
            response: "Found information".to_string(),
        })];
        let executor = ToolExecutor::new(tools, security);

        let agent = ToolAwareAgent::new(provider, executor, 10);

        let result = agent.run("Search for something", "You are helpful", "test", 0.7)
            .await
            .unwrap();

        assert_eq!(result, "Based on the search, the answer is 42.");
    }

    #[tokio::test]
    async fn agent_max_iterations_error() {
        // Create responses that always request tools
        let mut responses = Vec::new();
        for _ in 0..15 {
            responses.push(ChatResponse {
                message: Message {
                    role: MessageRole::Assistant,
                    content: vec![MessageContent::ToolUse {
                        id: "call_1".to_string(),
                        name: "search".to_string(),
                        input: json!({}),
                    }],
                },
                stop_reason: StopReason::ToolUse,
            });
        }

        let provider = Arc::new(MockProvider::new(responses));

        let security = Arc::new(SecurityPolicy::default());
        let tools: Vec<Box<dyn Tool>> = vec![Box::new(MockTool {
            name: "search".to_string(),
            response: "result".to_string(),
        })];
        let executor = ToolExecutor::new(tools, security);

        let agent = ToolAwareAgent::new(provider, executor, 5);

        let result = agent.run("test", "system", "test", 0.7).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("exceeded maximum iterations"));
    }

    #[tokio::test]
    async fn agent_fallback_to_simple_chat_when_no_tool_support() {
        struct SimpleProvider;

        #[async_trait]
        impl Provider for SimpleProvider {
            async fn chat_with_system(
                &self,
                _system_prompt: Option<&str>,
                message: &str,
                _model: &str,
                _temperature: f64,
            ) -> anyhow::Result<String> {
                Ok(format!("Simple: {message}"))
            }

            fn supports_tools(&self) -> bool {
                false
            }
        }

        let provider = Arc::new(SimpleProvider);
        let security = Arc::new(SecurityPolicy::default());
        let executor = ToolExecutor::new(vec![], security);

        let agent = ToolAwareAgent::new(provider, executor, 10);

        let result = agent.run("Hello", "System", "model", 0.7).await.unwrap();
        assert_eq!(result, "Simple: Hello");
    }
}
