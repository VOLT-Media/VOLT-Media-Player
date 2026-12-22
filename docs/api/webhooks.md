# Webhooks

A webhook is a message that VOLT sends to an address of yours when something happens, such as a finished recording. This page is for people who receive them in a script or service of their own.

## Set one up

Only the server's owner can add a webhook: open **Webhooks** in server admin, enter the address, and choose where it goes and which events to send. **Another app** sends JSON and is the one for your own programs. **Discord** and **Slack** get one readable sentence for a chat.

- An address on the internet must use `https`.
- For an address in your home network, tick **This is a device at home**. Otherwise VOLT refuses it. Discord and Slack don't have this choice.
- A server can have up to 25 webhooks.

The secret for checking signatures is shown once, so copy it then. You can replace it later.

The same can be done over [GraphQL](README.md#graphql) with `webhooks`, `webhookEventTypes`, `webhookDeliveries`, `createWebhook`, `updateWebhook`, `deleteWebhook`, `replaceWebhookSecret`, `testWebhook` and `resendWebhookDelivery`.

## Events

| Event | When | Fields in `data` |
| --- | --- | --- |
| `playback.started`, `playback.paused`, `playback.resumed`, `playback.stopped` | Somebody plays a title | `playback_session_id`, `user`, `device`, `title`, `position_ms`, `runtime_ms`, `progress_percent`, `finished` |
| `library.titles_added` | A scan found new titles | `library_id`, `first_import`, `total_count`, `titles` |
| `recording.completed`, `recording.failed` | A recording ended | `recording_id`, `title`, `channel_name` |
| `server.problem`, `server.problem_cleared` | The server has a problem, or it is over | `code`, `title` |
| `user.created` | There is a new account | `user` |
| `user.sign_in_failed` | A sign-in didn't work | `reason` |

`user` has `id` and `name`. `device` has `name` and `platform`. A title has `type`, `id`, `title`, `year` and `ids`. Episodes also have `season`, `episode` and `series`. A field without a value can be missing or `null`.

**Send a test** sends an event called `webhook.test` with empty `data`.

Webhooks don't contain network addresses or file paths. A failed sign-in never says what was typed.

## The message

VOLT sends a `POST` request with a JSON body:

```json
{
  "id": "msg_...",
  "type": "webhook.test",
  "timestamp": "2026-12-22T13:20:59.105Z",
  "server": { "name": "VOLT", "version": "0.1.0" },
  "summary": "This is a test from VOLT. The webhook works.",
  "data": {}
}
```

`summary` is one sentence for people. Use `type` and `data` in programs.

## Check the signature

JSON webhooks are signed the way the [Standard Webhooks](https://www.standardwebhooks.com/) specification describes, so its libraries work too. Discord and Slack messages have no signature.

| Header | Value |
| --- | --- |
| `webhook-id` | The same as `id` in the body. It stays the same when VOLT tries again, so use it to ignore repeats. |
| `webhook-timestamp` | When this attempt was sent, in seconds since 1970. |
| `webhook-signature` | `v1,` and the signature in Base64. |

The signature is an HMAC with SHA-256 over the id, the timestamp and the body, joined by dots. The key is the part of the secret after `whsec_`, decoded from Base64. Use the body exactly as it arrived, before any JSON parsing.

```python
import base64, hashlib, hmac, time

def verify(secret, headers, body, tolerance=300):
    """headers: names in lower case. body: the raw bytes."""
    message_id = headers["webhook-id"]
    timestamp = headers["webhook-timestamp"]
    if abs(time.time() - int(timestamp)) > tolerance:
        return False
    key = base64.b64decode(secret.removeprefix("whsec_"))
    signed = f"{message_id}.{timestamp}.".encode() + body
    expected = base64.b64encode(hmac.new(key, signed, hashlib.sha256).digest()).decode()
    return any(
        hmac.compare_digest(part.removeprefix("v1,"), expected)
        for part in headers["webhook-signature"].split()
        if part.startswith("v1,")
    )
```

The time check stops somebody from sending an old message again. Five minutes is a common choice.

## Answers and retries

- Any status from 200 to 299 means the message arrived.
- `410 Gone` tells VOLT to stop trying.
- After anything else VOLT tries again after 10 seconds, 1 minute, 5 minutes, 30 minutes, 2 hours and 6 hours. It waits longer if you answer with `Retry-After`.
- VOLT doesn't follow redirects.

**History** next to a webhook lists recent deliveries and can send one again. The code is in `server/crates/volt-server-core/src/integrations`.
