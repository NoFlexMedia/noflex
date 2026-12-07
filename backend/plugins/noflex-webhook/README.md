# noflex-webhook

A first-party plugin that POSTs NoFlex domain events (added to the library, now playing, favorites, ...) as JSON to any HTTP endpoint: Gotify, ntfy, Discord, Slack, or your own receiver. Each delivery attempt makes one POST through the capability-gated `host-net` import.

## Configuration

Set these from the admin UI (the Settings button beside the plugin on the Plugins tab), or in files:

| Setting      | Kind   | What it's for                                                                                                      |
| ------------ | ------ | ------------------------------------------------------------------------------------------------------------------ |
| `url`        | config | The endpoint every event is POSTed to. Missing or empty, the plugin logs an error once and every event is dropped. |
| `auth_token` | secret | Sent as `Authorization: Bearer <token>`. If it can't be read, the plugin warns and sends without the header.       |

Enable `scan_summaries` to also post `scan-completed` with `library`, `added`, `updated` and `removed` (file counts). Paths, titles and work IDs are not sent with the summary.

In files, `url` and `scan_summaries` go in the server's `config.toml` and `auth_token` in `webhook.toml` in a secret tier (`/etc/noflex/secrets/`, `/var/lib/noflex/secrets/`, `$XDG_CONFIG_HOME/noflex/secrets/`). A value set from the admin UI wins over both, and changing one reloads the plugin.

```toml
# config.toml
[plugin.per_plugin_config.webhook]
url = "https://ntfy.example.com/noflex"
```

```toml
# $XDG_CONFIG_HOME/noflex/secrets/webhook.toml
auth_token = "my-token"
```

User activity is off until an administrator grants the subscribed topics, for chosen users or everyone, in Administration → Plugins → Access. For example, forward marks from one user and playback-stop notifications from all users. Grants apply at once. `work-added` does not contain user activity and does not require a grant.

## Payload

Every POST carries `content-type: application/json` and a flat body:

```json
{ "event": "<kind>", "data": { "...": "the event's fields" } }
```

`<kind>` is the `DomainEvent` machine name, which is also what a manifest's `events` filter subscribes to. IDs (`user`, `work`, `media_file`) are hyphenated UUID strings.

| `event`            | `data`                                     |
| ------------------ | ------------------------------------------ |
| `work-added`       | `{"work", "title"}`                        |
| `work-played`      | `{"user", "work", "title"}`                |
| `favorite`         | `{"user", "work", "title", "favorite"}`    |
| `progress-at-stop` | `{"user", "work", "title", "position_ms"}` |
| `playback-started` | `{"user", "work", "title", "media_file"}`  |
| `playback-stopped` | `{"user", "work", "title", "media_file"}`  |

## Delivery

Live deliveries are best effort and are not retried. To enable bounded retries for scan summaries, set `scan_summaries = true` and grant [durable delivery](../../../docs/CONFIGURATION.md#durable-plugin-events) of `scan-completed` in Administration → Plugins → Access.

Durable delivery retries temporary connection failures and HTTP 408, 425, 429, and 5xx responses. Other HTTP rejections (including 401 and 403) are not retried. Redirects are never followed. Retries are limited by the server's retry policy and event retention; delivery is not guaranteed.

Every POST includes `X-NoFlex-Event-Id`, the NoFlex event UUID. Retries of the same event carry the same ID. Receivers should record the ID when they apply the event's side effects and return success for an already-processed ID without applying them again.

## Egress

The manifest grants `http_egress_hosts = ["*"]`, because the destination is whatever URL the operator sets, LAN receivers included, and can't be listed at build time. The host warns about the unrestricted grant at load and audit-logs every request, so the audit log records where events went.
