# HTTP GET Tool - Usage Guide

## What Was Implemented

A generic HTTP GET tool that allows zeroclaw to fetch data from web APIs and public endpoints.

## Features

- ✅ Fetch data from any allowed domain
- ✅ HTTPS-only by default (configurable)
- ✅ Domain allowlist for security
- ✅ Blocks local/private hosts
- ✅ Custom HTTP headers support
- ✅ 30-second timeout
- ✅ Rate limiting via SecurityPolicy
- ✅ Automatic redirect following (up to 5 redirects)

## Configuration

Your config at `~/.zeroclaw/config.toml` now includes:

```toml
[http_tool]
enabled = true
allowed_domains = ["*"]  # "*" allows any domain
allow_http = false       # Only HTTPS (set to true if you need HTTP)
```

### Domain Allowlist

For security, you can restrict which domains the tool can access:

```toml
# Allow all domains (default in your config)
allowed_domains = ["*"]

# Allow specific domains only
allowed_domains = ["api.weather.gov", "api.github.com"]

# Subdomains are automatically allowed
# "github.com" allows "api.github.com", "raw.githubusercontent.com", etc.
```

## How Zeroclaw Will Use It

When you ask zeroclaw to fetch web data, it can now use the `http_get` tool:

**Example 1: Weather Data**
```
You: "Get the current weather in Long Island City, NY"

Zeroclaw will:
1. Use http_get to fetch from weather.gov API
2. Parse the JSON response
3. Present the weather forecast
```

**Example 2: GitHub API**
```
You: "What's the latest release of anthropics/claude-code?"

Zeroclaw will:
1. http_get("https://api.github.com/repos/anthropics/claude-code/releases/latest")
2. Parse the JSON
3. Return release info
```

**Example 3: RSS Feeds**
```
You: "Get the latest posts from https://example.com/feed.xml"

Zeroclaw will:
1. http_get the RSS feed
2. Parse the XML
3. Summarize the latest posts
```

## Tool Parameters

The tool accepts these parameters:

```json
{
  "url": "https://api.weather.gov/gridpoints/OKX/35,37/forecast",
  "headers": {  // Optional
    "Accept": "application/json",
    "User-Agent": "MyApp/1.0"
  }
}
```

## Security Features

1. **HTTPS Only**: HTTP is blocked by default (unless you set `allow_http = true`)
2. **No Private Hosts**: Blocks localhost, 127.0.0.1, 192.168.x.x, 10.x.x.x, etc.
3. **Domain Allowlist**: Only allowed domains can be accessed
4. **Timeout**: 30-second timeout prevents hanging
5. **Rate Limiting**: Respects your `max_actions_per_hour` setting

## Limitations

- **GET only**: No POST/PUT/DELETE (yet - can be added if needed)
- **No JavaScript**: Can't render JS-heavy sites (use browser tool for that)
- **No authentication**: Can't handle OAuth flows (use Composio for that)
- **Text response only**: Returns raw response body as text

## Testing the Implementation

All tests passed ✅:
- ✅ Validates HTTPS URLs
- ✅ Allows HTTP when configured
- ✅ Blocks localhost/private IPs
- ✅ Enforces domain allowlist
- ✅ Handles wildcards
- ✅ Blocks in read-only mode
- ✅ Respects rate limits

## Weather API Example

The weather.gov API works like this:

1. **Get grid coordinates for a location**:
   ```
   GET https://api.weather.gov/points/{latitude},{longitude}
   ```

2. **Get forecast from grid coordinates**:
   ```
   GET https://api.weather.gov/gridpoints/{office}/{gridX},{gridY}/forecast
   ```

Example for Long Island City, NY (40.7447, -73.9485):
```
https://api.weather.gov/points/40.7447,-73.9485
→ Returns forecast URL
https://api.weather.gov/gridpoints/OKX/35,37/forecast
→ Returns detailed forecast
```

## Next Steps

Now when you ask zeroclaw about weather, it should be able to:
1. Determine your location (you mentioned Long Island City, NY)
2. Call weather.gov API with http_get
3. Parse the JSON forecast
4. Present the weather information

Try asking again: **"What's the weather forecast for Long Island City, NY?"**
