use super::traits::{Tool, ToolResult};
use crate::config::Config;
use crate::cron::{add_job, list_jobs, remove_job};
use anyhow::Result;
use async_trait::async_trait;
use chrono::{Datelike, Duration, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Tool for managing scheduled tasks and reminders
pub struct CronTool {
    config: Arc<Mutex<Config>>,
}

impl CronTool {
    pub fn new(config: Config) -> Self {
        Self {
            config: Arc::new(Mutex::new(config)),
        }
    }

    /// Convert natural language time to cron expression
    /// Examples: "in 5 minutes", "in 1 hour", "in 2 hours", "at 3pm", "daily at 9am"
    fn parse_natural_time(time_str: &str, user_timezone: Option<&str>) -> Result<String> {
        let time_str = time_str.trim().to_lowercase();

        // Handle "in X minutes/hours"
        if time_str.starts_with("in ") {
            let parts: Vec<&str> = time_str.split_whitespace().collect();
            if parts.len() >= 3 {
                let amount: i64 = parts[1].parse()?;
                let unit = parts[2];

                let target_time = if unit.starts_with("minute") {
                    Utc::now() + Duration::minutes(amount)
                } else if unit.starts_with("hour") {
                    Utc::now() + Duration::hours(amount)
                } else if unit.starts_with("second") {
                    Utc::now() + Duration::seconds(amount)
                } else {
                    anyhow::bail!("Unsupported time unit: {unit}. Use 'minutes', 'hours', or 'seconds'");
                };

                // One-time cron: run at specific minute and hour, any day
                let minute = target_time.minute();
                let hour = target_time.hour();
                let day = target_time.day();
                let month = target_time.month();
                return Ok(format!("{minute} {hour} {day} {month} *"));
            }
        }

        // Handle "every X minutes/hours"
        if time_str.starts_with("every ") {
            let parts: Vec<&str> = time_str.split_whitespace().collect();
            if parts.len() >= 3 {
                let amount: u32 = parts[1].parse()?;
                let unit = parts[2];

                return if unit.starts_with("minute") {
                    Ok(format!("*/{amount} * * * *"))
                } else if unit.starts_with("hour") {
                    Ok(format!("0 */{amount} * * *"))
                } else {
                    anyhow::bail!("Unsupported time unit for 'every': {unit}");
                };
            }
        }

        // Handle "at HH:MM[am/pm]" - one-time absolute time today
        if time_str.starts_with("at ") {
            let time_part = time_str.strip_prefix("at ").unwrap().trim();

            // Handle "5:31pm" or "17:31" format
            if let Some((hour_min, am_pm)) = time_part.split_once(|c: char| c == 'a' || c == 'p') {
                // Format: "5:31pm" or "5pm"
                let is_pm = am_pm.starts_with('m') && time_part.contains("pm");

                if let Some((hour_str, min_str)) = hour_min.split_once(':') {
                    // Has minutes: "5:31pm"
                    let mut hour: u32 = hour_str.trim().parse()?;
                    let minute: u32 = min_str.trim().parse()?;

                    if is_pm && hour != 12 {
                        hour += 12;
                    } else if !is_pm && hour == 12 {
                        hour = 0;
                    }

                    // Convert from user's timezone to UTC if timezone provided
                    if let Some(tz_str) = user_timezone {
                        let tz: Tz = tz_str.parse().map_err(|_| anyhow::anyhow!("Invalid timezone: {}", tz_str))?;
                        let now_in_tz = Utc::now().with_timezone(&tz);
                        let target_time = tz.ymd(
                            now_in_tz.year(),
                            now_in_tz.month(),
                            now_in_tz.day()
                        ).and_hms_opt(hour, minute, 0).ok_or_else(|| anyhow::anyhow!("Invalid time"))?;
                        let utc_time = target_time.with_timezone(&Utc);
                        return Ok(format!("{} {} {} {} *", utc_time.minute(), utc_time.hour(), utc_time.day(), utc_time.month()));
                    } else {
                        // No timezone - assume UTC
                        let now = Utc::now();
                        return Ok(format!("{minute} {hour} {} {} *", now.day(), now.month()));
                    }
                } else {
                    // No minutes: "5pm"
                    let mut hour: u32 = hour_min.trim().parse()?;

                    if is_pm && hour != 12 {
                        hour += 12;
                    } else if !is_pm && hour == 12 {
                        hour = 0;
                    }

                    // Convert from user's timezone to UTC if timezone provided
                    if let Some(tz_str) = user_timezone {
                        let tz: Tz = tz_str.parse().map_err(|_| anyhow::anyhow!("Invalid timezone: {}", tz_str))?;
                        let now_in_tz = Utc::now().with_timezone(&tz);
                        let target_time = tz.ymd(
                            now_in_tz.year(),
                            now_in_tz.month(),
                            now_in_tz.day()
                        ).and_hms_opt(hour, 0, 0).ok_or_else(|| anyhow::anyhow!("Invalid time"))?;
                        let utc_time = target_time.with_timezone(&Utc);
                        return Ok(format!("{} {} {} {} *", utc_time.minute(), utc_time.hour(), utc_time.day(), utc_time.month()));
                    } else {
                        // No timezone - assume UTC
                        let now = Utc::now();
                        return Ok(format!("0 {hour} {} {} *", now.day(), now.month()));
                    }
                }
            } else if let Some((hour_str, min_str)) = time_part.split_once(':') {
                // 24-hour format: "17:31"
                let hour: u32 = hour_str.trim().parse()?;
                let minute: u32 = min_str.trim().parse()?;

                // Convert from user's timezone to UTC if timezone provided
                if let Some(tz_str) = user_timezone {
                    let tz: Tz = tz_str.parse().map_err(|_| anyhow::anyhow!("Invalid timezone: {}", tz_str))?;
                    let now_in_tz = Utc::now().with_timezone(&tz);
                    let target_time = tz.ymd(
                        now_in_tz.year(),
                        now_in_tz.month(),
                        now_in_tz.day()
                    ).and_hms_opt(hour, minute, 0).ok_or_else(|| anyhow::anyhow!("Invalid time"))?;
                    let utc_time = target_time.with_timezone(&Utc);
                    return Ok(format!("{} {} {} {} *", utc_time.minute(), utc_time.hour(), utc_time.day(), utc_time.month()));
                } else {
                    // No timezone - assume UTC
                    let now = Utc::now();
                    return Ok(format!("{minute} {hour} {} {} *", now.day(), now.month()));
                }
            }
        }

        // Handle "daily at HH:MM" or "daily at Hpm/Ham"
        if time_str.starts_with("daily ") || time_str.starts_with("every day") {
            // Extract time portion - look for patterns like "9am", "3pm", "09:00", "15:30"
            if let Some(time_part) = time_str.split("at").nth(1) {
                let time_part = time_part.trim();

                // Handle "9am" or "3pm" format
                if time_part.ends_with("am") || time_part.ends_with("pm") {
                    let is_pm = time_part.ends_with("pm");
                    let hour_str = time_part.trim_end_matches("am").trim_end_matches("pm").trim();
                    let mut hour: u32 = hour_str.parse()?;

                    if is_pm && hour != 12 {
                        hour += 12;
                    } else if !is_pm && hour == 12 {
                        hour = 0;
                    }

                    return Ok(format!("0 {hour} * * *"));
                }

                // Handle "09:00" or "15:30" format
                if let Some((hour_str, min_str)) = time_part.split_once(':') {
                    let hour: u32 = hour_str.trim().parse()?;
                    let minute: u32 = min_str.trim().parse()?;
                    return Ok(format!("{minute} {hour} * * *"));
                }
            }
        }

        // If no pattern matches, assume it's already a cron expression
        Ok(time_str.to_string())
    }
}

#[async_trait]
impl Tool for CronTool {
    fn name(&self) -> &str {
        "cron"
    }

    fn description(&self) -> &str {
        "Schedule tasks and reminders. Actions: 'add' (schedule a task), 'list' (show scheduled tasks), 'remove' (cancel a task by ID). \
        For 'add', use natural language like 'in 5 minutes', 'in 2 hours', 'at 5:31pm', 'at 17:30', 'every 10 minutes', 'daily at 9am', or raw cron expressions. \
        IMPORTANT: When scheduling specific times (like 'at 5:30pm'), provide the user's 'timezone' parameter (e.g., 'America/New_York') so times are converted to UTC correctly. \
        Set 'channel' (e.g., 'whatsapp') and 'recipient' (e.g., phone number) to deliver results. \
        Use 'task_type': 'reminder' for simple messages or 'agent_task' for complex work requiring tools (API calls, web scraping, etc.)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["add", "list", "remove"],
                    "description": "The action to perform: add a scheduled task, list all tasks, or remove a task"
                },
                "when": {
                    "type": "string",
                    "description": "When to run (for 'add' action). Examples: 'in 5 minutes', 'in 2 hours', 'at 5:31pm', 'at 17:30', 'every 10 minutes', 'daily at 9am', or cron expression like '*/5 * * * *'"
                },
                "message": {
                    "type": "string",
                    "description": "The reminder message or task description (for 'add' action)"
                },
                "channel": {
                    "type": "string",
                    "description": "Channel to send the result to (e.g., 'whatsapp'). Required for reminders."
                },
                "recipient": {
                    "type": "string",
                    "description": "Recipient identifier (e.g., phone number like '+1234567890' for WhatsApp). Required for reminders."
                },
                "task_type": {
                    "type": "string",
                    "enum": ["reminder", "agent_task"],
                    "description": "Type of task: 'reminder' for simple message delivery, 'agent_task' for complex work requiring agent tools (API calls, web scraping, etc.). Defaults to 'reminder'."
                },
                "timezone": {
                    "type": "string",
                    "description": "User's timezone for time conversion (e.g., 'America/New_York', 'Europe/London', 'Asia/Tokyo'). Required when 'when' contains a specific time like 'at 5:30pm'. The tool will convert to UTC automatically. Check memory for user's timezone, or ask if unknown."
                },
                "id": {
                    "type": "string",
                    "description": "The job ID to remove (for 'remove' action)"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, params: Value) -> Result<ToolResult> {
        let action = match params.get("action").and_then(|a| a.as_str()) {
            Some(a) => a,
            None => {
                return Ok(ToolResult {
                    success: false,
                    output: String::new(),
                    error: Some("Missing required parameter: action".into()),
                })
            }
        };

        let config = self.config.lock().await;

        match action {
            "list" => match list_jobs(&config) {
                Ok(jobs) => {
                    if jobs.is_empty() {
                        Ok(ToolResult {
                            success: true,
                            output: "No scheduled tasks.".into(),
                            error: None,
                        })
                    } else {
                        let mut output = format!("📅 {} scheduled task(s):\n\n", jobs.len());
                        for job in jobs {
                            let last_run = job
                                .last_run
                                .map(|d| d.to_rfc3339())
                                .unwrap_or_else(|| "never".into());
                            output.push_str(&format!(
                                "• ID: {}\n  Schedule: {}\n  Next run: {}\n  Last run: {}\n  Command: {}\n\n",
                                job.id,
                                job.expression,
                                job.next_run.to_rfc3339(),
                                last_run,
                                job.command
                            ));
                        }
                        Ok(ToolResult {
                            success: true,
                            output,
                            error: None,
                        })
                    }
                }
                Err(e) => Ok(ToolResult {
                    success: false,
                    output: String::new(),
                    error: Some(format!("Failed to list jobs: {e}")),
                }),
            },

            "add" => {
                let when = match params.get("when").and_then(|w| w.as_str()) {
                    Some(w) => w,
                    None => {
                        return Ok(ToolResult {
                            success: false,
                            output: String::new(),
                            error: Some("Missing required parameter: when".into()),
                        })
                    }
                };

                let message = match params.get("message").and_then(|m| m.as_str()) {
                    Some(m) => m,
                    None => {
                        return Ok(ToolResult {
                            success: false,
                            output: String::new(),
                            error: Some("Missing required parameter: message".into()),
                        })
                    }
                };

                // Get channel and recipient (optional for now, but recommended)
                let channel = params
                    .get("channel")
                    .and_then(|c| c.as_str())
                    .unwrap_or("whatsapp");
                let recipient = params.get("recipient").and_then(|r| r.as_str());

                // Get task type (default to reminder)
                let task_type = params
                    .get("task_type")
                    .and_then(|t| t.as_str())
                    .unwrap_or("reminder");

                let timezone = params.get("timezone").and_then(|tz| tz.as_str());

                // Parse natural language or cron expression
                let cron_expr = match Self::parse_natural_time(when, timezone) {
                    Ok(expr) => expr,
                    Err(e) => {
                        return Ok(ToolResult {
                            success: false,
                            output: String::new(),
                            error: Some(format!("Invalid time format: {e}")),
                        })
                    }
                };

                // Generate appropriate command based on task type and context
                let command = if let Some(recipient) = recipient {
                    // Generate curl command to call gateway endpoint
                    match task_type {
                        "agent_task" => {
                            // For complex tasks, use /agent-task endpoint (full agent capabilities)
                            let escaped_message = message.replace('"', "\\\"").replace('\'', "'\\''");
                            let escaped_recipient = recipient.replace('"', "\\\"");
                            format!(
                                "curl -s -X POST http://127.0.0.1:8080/agent-task \
                                 -H 'Content-Type: application/json' \
                                 -H 'X-Internal-Secret: zeroclaw-internal' \
                                 -d '{{\"prompt\":\"{}\",\"channel\":\"{}\",\"to\":\"{}\"}}'",
                                escaped_message, channel, escaped_recipient
                            )
                        }
                        _ => {
                            // For simple reminders, use /send endpoint
                            let reminder_text = format!("⏰ REMINDER: {}", message);
                            let escaped_message = reminder_text.replace('"', "\\\"").replace('\'', "'\\''");
                            let escaped_recipient = recipient.replace('"', "\\\"");
                            format!(
                                "curl -s -X POST http://127.0.0.1:8080/send \
                                 -H 'Content-Type: application/json' \
                                 -H 'X-Internal-Secret: zeroclaw-internal' \
                                 -d '{{\"channel\":\"{}\",\"to\":\"{}\",\"message\":\"{}\"}}'",
                                channel, escaped_recipient, escaped_message
                            )
                        }
                    }
                } else {
                    // Fallback for jobs without channel context (legacy)
                    format!("echo 'REMINDER: {message}'")
                };

                match add_job(&config, &cron_expr, &command) {
                    Ok(job) => {
                        let task_label = if task_type == "agent_task" {
                            "Agent task"
                        } else {
                            "Reminder"
                        };
                        let delivery_info = if let Some(recipient) = recipient {
                            format!("\n• Deliver to: {} via {}", recipient, channel)
                        } else {
                            String::new()
                        };
                        Ok(ToolResult {
                            success: true,
                            output: format!(
                                "✅ {} scheduled!\n• ID: {}\n• When: {}\n• Task: {}{}• Next run: {}",
                                task_label, job.id, cron_expr, message, delivery_info, job.next_run.to_rfc3339()
                            ),
                            error: None,
                        })
                    }
                    Err(e) => Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(format!("Failed to add job: {e}")),
                    }),
                }
            }

            "remove" => {
                let id = match params.get("id").and_then(|i| i.as_str()) {
                    Some(i) => i,
                    None => {
                        return Ok(ToolResult {
                            success: false,
                            output: String::new(),
                            error: Some("Missing required parameter: id".into()),
                        })
                    }
                };

                match remove_job(&config, id) {
                    Ok(()) => Ok(ToolResult {
                        success: true,
                        output: format!("✅ Removed scheduled task: {id}"),
                        error: None,
                    }),
                    Err(e) => Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(format!("Failed to remove job: {e}")),
                    }),
                }
            }

            _ => Ok(ToolResult {
                success: false,
                output: String::new(),
                error: Some(format!("Unknown action: {action}. Use 'add', 'list', or 'remove'.")),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_in_minutes() {
        let result = CronTool::parse_natural_time("in 5 minutes", None).unwrap();
        assert!(result.contains("*"));
    }

    #[test]
    fn parse_in_hours() {
        let result = CronTool::parse_natural_time("in 2 hours", None).unwrap();
        assert!(result.contains("*"));
    }

    #[test]
    fn parse_every_minutes() {
        let result = CronTool::parse_natural_time("every 10 minutes", None).unwrap();
        assert_eq!(result, "*/10 * * * *");
    }

    #[test]
    fn parse_every_hours() {
        let result = CronTool::parse_natural_time("every 2 hours", None).unwrap();
        assert_eq!(result, "0 */2 * * *");
    }

    #[test]
    fn parse_daily_at_9am() {
        let result = CronTool::parse_natural_time("daily at 9am", None).unwrap();
        assert_eq!(result, "0 9 * * *");
    }

    #[test]
    fn parse_daily_at_3pm() {
        let result = CronTool::parse_natural_time("daily at 3pm", None).unwrap();
        assert_eq!(result, "0 15 * * *");
    }

    #[test]
    fn parse_raw_cron_expression() {
        let result = CronTool::parse_natural_time("*/5 * * * *", None).unwrap();
        assert_eq!(result, "*/5 * * * *");
    }
}
