# Reminders Implementation (Phase 1A + 1B)

## Overview

This document describes the implementation of the reminder and scheduled task system for ZeroClaw, enabling users to create time-based reminders and complex scheduled tasks via WhatsApp (or other channels).

## Architecture

### Components

1. **Gateway Endpoints** (`src/gateway/mod.rs`)
   - `POST /send` - Simple message delivery endpoint
   - `POST /agent-task` - Complex agent task execution endpoint

2. **Cron Tool** (`src/tools/cron.rs`)
   - Enhanced to accept channel and recipient parameters
   - Generates curl commands to gateway endpoints
   - Supports two task types: `reminder` and `agent_task`

3. **WhatsApp Handler** (`src/gateway/mod.rs`)
   - Injects channel context into system prompt
   - Agent knows sender and channel for creating reminders

4. **Scheduler** (`src/cron/scheduler.rs`)
   - Polls database for due jobs (unchanged)
   - Executes scheduled commands (curl to gateway)

## Flow Diagrams

### Simple Reminder Flow

```
User (WhatsApp): "Remind me in 2 minutes to text my sister"
    ↓
Gateway receives message → Agent starts with enhanced system prompt
    ↓
Agent sees context:
  - Channel: whatsapp
  - Recipient: +1234567890
    ↓
Agent calls cron tool:
  {
    "action": "add",
    "when": "in 2 minutes",
    "message": "text my sister",
    "channel": "whatsapp",
    "recipient": "+1234567890",
    "task_type": "reminder"
  }
    ↓
Cron tool generates command:
  curl -X POST http://127.0.0.1:3030/send \
    -d '{"channel":"whatsapp","to":"+1234567890","message":"⏰ REMINDER: text your sister"}'
    ↓
Job stored in SQLite with cron expression: "45 14 16 2 *" (specific time)
    ↓
Scheduler polls every 5 seconds, finds due job at 2:45 PM
    ↓
Scheduler executes curl command → Gateway /send endpoint receives request
    ↓
Gateway calls WhatsApp API → User receives reminder ✅
```

### Complex Agent Task Flow

```
User: "Tomorrow at 9am, check the weather for New York and send me the forecast"
    ↓
Agent interprets as complex task requiring tools
    ↓
Agent calls cron tool:
  {
    "action": "add",
    "when": "tomorrow at 9am",
    "message": "Check the weather forecast for New York and report it to me",
    "channel": "whatsapp",
    "recipient": "+1234567890",
    "task_type": "agent_task"
  }
    ↓
Cron tool generates command:
  curl -X POST http://127.0.0.1:3030/agent-task \
    -d '{"prompt":"Check weather...","channel":"whatsapp","to":"+123"}'
    ↓
Tomorrow at 9am: Scheduler executes curl → Gateway /agent-task receives request
    ↓
Gateway creates NEW agent session with full tool access
    ↓
Agent uses tools to check weather (web scraping, API calls, etc.)
    ↓
Agent returns result: "🌤️ New York: 72°F, partly cloudy, 10% chance of rain"
    ↓
Gateway sends result via WhatsApp → User receives weather report ✅
```

## API Reference

### POST /send

Send a message to a specific channel and recipient.

**Request:**
```json
{
  "channel": "whatsapp",
  "to": "+1234567890",
  "message": "⏰ REMINDER: text your sister"
}
```

**Response:**
```json
{
  "status": "ok",
  "channel": "whatsapp"
}
```

**Authentication:** Requires bearer token (pairing)

**Use case:** Simple message delivery from scheduled tasks

---

### POST /agent-task

Execute a complex task with full agent capabilities and deliver result.

**Request:**
```json
{
  "prompt": "Check the weather forecast for New York and the next 7 subway arrivals to Queensboro Plaza",
  "channel": "whatsapp",
  "to": "+1234567890"
}
```

**Response:**
```json
{
  "status": "ok",
  "message": "Agent task completed and result delivered"
}
```

**Authentication:** Requires bearer token (pairing)

**Use case:** Complex scheduled work requiring tools (API calls, web scraping, file operations, etc.)

---

### Cron Tool Parameters

**Schema:**
```json
{
  "action": "add",
  "when": "in 2 minutes",              // Natural language or cron expression
  "message": "Task description",
  "channel": "whatsapp",               // Optional, defaults to "whatsapp"
  "recipient": "+1234567890",          // Required for delivery
  "task_type": "reminder"              // "reminder" or "agent_task"
}
```

**Task Types:**
- `reminder`: Simple message delivery (uses `/send` endpoint)
- `agent_task`: Complex work with full agent capabilities (uses `/agent-task` endpoint)

## Testing

### Manual Testing

#### Test 1: Simple Reminder (2 minutes)

1. Start gateway:
   ```bash
   zeroclaw gateway --host 127.0.0.1 --port 3030
   ```

2. Send WhatsApp message:
   ```
   "Remind me in 2 minutes to check the oven"
   ```

3. Expected behavior:
   - Agent acknowledges: "✅ Reminder scheduled! ID: xxx, When: [time], ..."
   - 2 minutes later: Receive WhatsApp message: "⏰ REMINDER: check the oven"

#### Test 2: Complex Scheduled Task (Tomorrow 9am)

1. Send WhatsApp message:
   ```
   "Tomorrow at 9am, check the weather for San Francisco and send me the forecast"
   ```

2. Expected behavior:
   - Agent acknowledges: "✅ Agent task scheduled! ID: xxx, When: tomorrow at 9am, ..."
   - Tomorrow at 9am: Receive weather forecast via WhatsApp

#### Test 3: List Scheduled Tasks

1. Send WhatsApp message:
   ```
   "List my scheduled reminders"
   ```

2. Expected behavior:
   - Agent shows all pending jobs with IDs, schedules, and next run times

#### Test 4: Cancel Reminder

1. Send WhatsApp message:
   ```
   "Cancel reminder [ID]"
   ```

2. Expected behavior:
   - Agent confirms: "✅ Removed scheduled task: [ID]"

### Verification

Check scheduler logs:
```bash
tail -f ~/.zeroclaw/logs/scheduler.log
```

Check cron database:
```bash
sqlite3 ~/.zeroclaw/workspace/cron/jobs.db "SELECT * FROM cron_jobs;"
```

Check gateway logs for `/send` and `/agent-task` hits:
```bash
tail -f ~/.zeroclaw/logs/gateway.log | grep -E '/send|/agent-task'
```

## Security Considerations

1. **Authentication**: Both `/send` and `/agent-task` require bearer token authentication (pairing)

2. **Command Injection**: Curl commands escape quotes properly:
   ```rust
   let escaped = message.replace('"', "\\\"").replace('\'', "'\\''");
   ```

3. **Rate Limiting**: Gateway has body size limits (64KB) to prevent abuse

4. **Localhost Only**: Curl commands target `127.0.0.1:3030` (localhost), not exposed to internet

## Limitations (Current Phase)

❌ **No stateful tasks** - Can't track "last price" across runs (Phase 2)
❌ **WhatsApp only** - Other channels not yet implemented
❌ **No job state persistence** - Can't update task state after execution (Phase 2)
❌ **No conditional messaging** - Agent can't decide "don't message if unchanged" (Phase 2)

## Next Steps (Phase 2)

1. Add `job_type`, `agent_config`, `job_state` columns to cron_jobs table
2. Implement stateful recurring tasks (flight price monitoring)
3. Add support for other channels (Telegram, Discord)
4. Enable conditional messaging based on state changes

## Troubleshooting

### Reminder not delivered

1. Check if scheduler is running:
   ```bash
   zeroclaw daemon
   ```

2. Check if gateway is running and accessible:
   ```bash
   curl http://127.0.0.1:3030/health
   ```

3. Check cron job was created:
   ```bash
   sqlite3 ~/.zeroclaw/workspace/cron/jobs.db "SELECT * FROM cron_jobs;"
   ```

4. Check scheduler logs for execution errors:
   ```bash
   tail -100 ~/.zeroclaw/logs/scheduler.log
   ```

### Gateway endpoints return 401 Unauthorized

- Gateway requires pairing tokens
- Make sure you've paired via `POST /pair` first
- Check gateway config: `require_pairing = true`

### Curl command fails in scheduler

- Check if gateway is accessible from scheduler's context
- Verify `127.0.0.1:3030` is correct (not using tunnel URL)
- Check security policy allows `curl` command

## Examples

### Example 1: Medication Reminder
```
User: "Remind me every day at 8am to take my vitamins"
Agent: Schedules cron job with expression "0 8 * * *"
Result: Daily WhatsApp reminder at 8am
```

### Example 2: Meeting Prep
```
User: "Tomorrow at 2pm, check my calendar for the next 3 meetings and send me the details"
Agent: Schedules agent_task for tomorrow 2pm
Result: Agent uses calendar tools, formats meeting info, sends via WhatsApp
```

### Example 3: Price Alert
```
User: "In 30 minutes, check the price of AAPL stock and tell me if it's above $150"
Agent: Schedules agent_task for 30 minutes from now
Result: Agent scrapes/APIs for AAPL price, reports result with comparison
```

## Summary

✅ Phase 1A: Simple reminders work end-to-end
✅ Phase 1B: Complex agent tasks work with full tool access
✅ WhatsApp integration complete
✅ Gateway endpoints secure and authenticated
✅ Cron tool enhanced with channel context
✅ Scheduler executes curl commands to deliver results

**Ready for production testing!** 🚀
