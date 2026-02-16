use async_trait::async_trait;

use super::{ChatResponse, Message};
use crate::tools::ToolSpec;

#[async_trait]
pub trait Provider: Send + Sync {
    async fn chat(&self, message: &str, model: &str, temperature: f64) -> anyhow::Result<String> {
        self.chat_with_system(None, message, model, temperature)
            .await
    }

    async fn chat_with_system(
        &self,
        system_prompt: Option<&str>,
        message: &str,
        model: &str,
        temperature: f64,
    ) -> anyhow::Result<String>;

    /// Chat with tool calling support
    /// Default implementation returns unsupported error
    async fn chat_with_tools(
        &self,
        _messages: &[Message],
        _tools: &[ToolSpec],
        _model: &str,
        _temperature: f64,
    ) -> anyhow::Result<ChatResponse> {
        Err(anyhow::anyhow!("Provider does not support tool calling"))
    }

    /// Check if this provider supports tool calling
    fn supports_tools(&self) -> bool {
        false
    }
}
