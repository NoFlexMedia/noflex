# noflex-webhook

A first-party plugin that POSTs NoFlex domain events (added to the library, now playing, favorites, ...) as JSON to any HTTP endpoint: Gotify, ntfy, Discord, Slack, or your own receiver. Each event becomes one POST, made by the host through the capability-gated `host-net` import.

## Configuration

Set both from the admin UI (the Settings button beside the plugin on the Plugins tab), or in files:

| Setting      | Kind   | What it's for                                                                                                      |
| ------------ | ------ | ------------------------------------------------------------------------------------------------------------------ |
| `url`        | config | The endpoint every event is POSTed to. Missing or empty, the plugin logs an error once and every event is dropped. |
| `auth_token` | secret | Sent as `Authorization: Bearer <token>`. If it can't be read, the plugin warns and sends without the header.       |

In files, `url` goes in the server's `config.toml` and `auth_token` in `webhook.toml` in a secret tier (`/etc/noflex/secrets/`, `/var/lib/noflex/secrets/`, `$XDG_CONFIG_HOME/noflex/secrets/`). A value set from the admin UI wins over both, and changing one reloads the plugin.

```toml
# config.toml
[plugin.per_plugin_config.webhook]
url = "https://ntfy.example.com/noflex"
```

```toml
# $XDG_CONFIG_HOME/noflex/secrets/webhook.toml
auth_token = "my-token"
```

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

Delivery is best effort. The plugin logs and drops every failure (a status of 400 or more, a refused connection, the 10 s timeout, or a `host-net` error such as a denied capability), and `notify` still returns `Ok`, so a dead endpoint never errors the host's dispatch loop. Redirects are never followed.

## Egress

The manifest grants `http_egress_hosts = ["*"]`, because the destination is whatever URL the operator sets, LAN receivers included, and can't be listed at build time. The host warns about the unrestricted grant at load and audit-logs every request, so the audit log records where events went.
