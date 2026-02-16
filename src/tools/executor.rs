use crate::providers::{MessageContent, ToolCall};
use crate::security::SecurityPolicy;
use crate::tools::{Tool, ToolResult, ToolSpec};
use std::collections::HashMap;
use std::sync::Arc;

/// Tool executor that handles tool execution with security and parallelization
#[derive(Clone)]
pub struct ToolExecutor {
    tools: Arc<HashMap<String, Box<dyn Tool>>>,
    tool_specs: Vec<ToolSpec>,
    security: Arc<SecurityPolicy>,
}

impl ToolExecutor {
    /// Create a new tool executor from a list of tools
    pub fn new(tools: Vec<Box<dyn Tool>>, security: Arc<SecurityPolicy>) -> Self {
        let mut tool_map = HashMap::new();
        let mut specs = Vec::new();

        for tool in tools {
            specs.push(tool.spec());
            tool_map.insert(tool.name().to_string(), tool);
        }

        Self {
            tools: Arc::new(tool_map),
            tool_specs: specs,
            security,
        }
    }

    /// Get tool specifications for all tools
    pub fn get_tool_specs(&self) -> &[ToolSpec] {
        &self.tool_specs
    }

    /// Execute multiple tool calls in parallel
    pub async fn execute_tools(&self, tool_calls: Vec<ToolCall>) -> Vec<ToolExecutionResult> {
        // Check if we're rate limited before executing ANY tools
        if !self.security.can_act() {
            let err_result = ToolExecutionResult {
                id: String::new(),
                name: String::new(),
                success: false,
                output: String::new(),
                error: Some("Rate limit exceeded. Maximum actions per hour reached.".to_string()),
            };
            return vec![err_result];
        }

        // Execute tools in parallel
        let mut handles = Vec::new();

        for call in tool_calls {
            let tools = Arc::clone(&self.tools);
            let security = self.security.clone();

            // Execute each tool in its own task
            let handle = tokio::spawn(async move {
                Self::execute_single(&tools, security, call).await
            });

            handles.push(handle);
        }

        // Wait for all tools to complete
        let mut results = Vec::new();
        for handle in handles {
            match handle.await {
                Ok(result) => results.push(result),
                Err(e) => results.push(ToolExecutionResult {
                    id: String::new(),
                    name: String::new(),
                    success: false,
                    output: String::new(),
                    error: Some(format!("Tool execution task failed: {e}")),
                }),
            }
        }

        results
    }

    /// Execute a single tool call
    async fn execute_single(
        tools: &HashMap<String, Box<dyn Tool>>,
        security: Arc<SecurityPolicy>,
        call: ToolCall,
    ) -> ToolExecutionResult {
        // Record action for rate limiting
        if !security.record_action() {
            return ToolExecutionResult {
                id: call.id,
                name: call.name,
                success: false,
                output: String::new(),
                error: Some("Rate limit exceeded".to_string()),
            };
        }

        // Look up tool
        let tool = match tools.get(&call.name) {
            Some(t) => t,
            None => {
                let tool_name = call.name.clone();
                return ToolExecutionResult {
                    id: call.id,
                    name: call.name,
                    success: false,
                    output: String::new(),
                    error: Some(format!("Tool '{}' not found", tool_name)),
                }
            }
        };

        // Execute tool
        match tool.execute(call.input).await {
            Ok(result) => ToolExecutionResult {
                id: call.id,
                name: call.name,
                success: result.success,
                output: result.output,
                error: result.error,
            },
            Err(e) => ToolExecutionResult {
                id: call.id,
                name: call.name,
                success: false,
                output: String::new(),
                error: Some(format!("Tool execution error: {e}")),
            },
        }
    }

    /// Convert tool execution results to message contents
    pub fn results_to_message_contents(results: &[ToolExecutionResult]) -> Vec<MessageContent> {
        results
            .iter()
            .map(|result| MessageContent::ToolResult {
                tool_use_id: result.id.clone(),
                content: if result.success {
                    result.output.clone()
                } else {
                    result
                        .error
                        .clone()
                        .unwrap_or_else(|| "Unknown error".to_string())
                },
                is_error: !result.success,
            })
            .collect()
    }
}

/// Result of executing a single tool
#[derive(Debug, Clone)]
pub struct ToolExecutionResult {
    pub id: String,
    pub name: String,
    pub success: bool,
    pub output: String,
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::traits::Tool;
    use async_trait::async_trait;
    use serde_json::json;

    // Mock tool for testing
    struct MockTool {
        name: String,
        should_succeed: bool,
    }

    #[async_trait]
    impl Tool for MockTool {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            "Mock tool for testing"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            json!({
                "type": "object",
                "properties": {}
            })
        }

        async fn execute(&self, _args: serde_json::Value) -> anyhow::Result<ToolResult> {
            if self.should_succeed {
                Ok(ToolResult {
                    success: true,
                    output: "success".to_string(),
                    error: None,
                })
            } else {
                Ok(ToolResult {
                    success: false,
                    output: String::new(),
                    error: Some("mock error".to_string()),
                })
            }
        }
    }

    fn create_test_executor() -> ToolExecutor {
        let security = Arc::new(SecurityPolicy::default());
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(MockTool {
                name: "tool1".to_string(),
                should_succeed: true,
            }),
            Box::new(MockTool {
                name: "tool2".to_string(),
                should_succeed: false,
            }),
        ];
        ToolExecutor::new(tools, security)
    }

    #[test]
    fn executor_creation() {
        let executor = create_test_executor();
        assert_eq!(executor.get_tool_specs().len(), 2);
        assert_eq!(executor.tools.len(), 2);
    }

    #[test]
    fn executor_specs() {
        let executor = create_test_executor();
        let specs = executor.get_tool_specs();
        assert_eq!(specs[0].name, "tool1");
        assert_eq!(specs[1].name, "tool2");
    }

    #[tokio::test]
    async fn execute_single_tool() {
        let executor = create_test_executor();
        let call = ToolCall {
            id: "call_1".to_string(),
            name: "tool1".to_string(),
            input: json!({}),
        };

        let results = executor.execute_tools(vec![call]).await;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "call_1");
        assert!(results[0].success);
        assert_eq!(results[0].output, "success");
    }

    #[tokio::test]
    async fn execute_tool_not_found() {
        let executor = create_test_executor();
        let call = ToolCall {
            id: "call_1".to_string(),
            name: "nonexistent".to_string(),
            input: json!({}),
        };

        let results = executor.execute_tools(vec![call]).await;
        assert_eq!(results.len(), 1);
        assert!(!results[0].success);
        assert!(results[0].error.as_ref().unwrap().contains("not found"));
    }

    #[tokio::test]
    async fn execute_multiple_tools_parallel() {
        let executor = create_test_executor();
        let calls = vec![
            ToolCall {
                id: "call_1".to_string(),
                name: "tool1".to_string(),
                input: json!({}),
            },
            ToolCall {
                id: "call_2".to_string(),
                name: "tool2".to_string(),
                input: json!({}),
            },
        ];

        let results = executor.execute_tools(calls).await;
        assert_eq!(results.len(), 2);

        // First tool should succeed
        let result1 = results.iter().find(|r| r.id == "call_1").unwrap();
        assert!(result1.success);

        // Second tool should fail
        let result2 = results.iter().find(|r| r.id == "call_2").unwrap();
        assert!(!result2.success);
    }

    #[test]
    fn results_to_message_contents_success() {
        let results = vec![ToolExecutionResult {
            id: "call_1".to_string(),
            name: "tool1".to_string(),
            success: true,
            output: "result".to_string(),
            error: None,
        }];

        let contents = ToolExecutor::results_to_message_contents(&results);
        assert_eq!(contents.len(), 1);

        match &contents[0] {
            MessageContent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                assert_eq!(tool_use_id, "call_1");
                assert_eq!(content, "result");
                assert!(!is_error);
            }
            _ => panic!("Expected ToolResult"),
        }
    }

    #[test]
    fn results_to_message_contents_error() {
        let results = vec![ToolExecutionResult {
            id: "call_1".to_string(),
            name: "tool1".to_string(),
            success: false,
            output: String::new(),
            error: Some("error occurred".to_string()),
        }];

        let contents = ToolExecutor::results_to_message_contents(&results);
        assert_eq!(contents.len(), 1);

        match &contents[0] {
            MessageContent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                assert_eq!(tool_use_id, "call_1");
                assert_eq!(content, "error occurred");
                assert!(is_error);
            }
            _ => panic!("Expected ToolResult"),
        }
    }
}
