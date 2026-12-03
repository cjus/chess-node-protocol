# Presets over CNP — draft 1

This is a **proposed CNP extension**. It is not an accepted addition to upstream CNP. It uses
CNP 1.0's transport, lifecycle, envelopes and error codes unchanged; the typed Rust markers
and limits are `cnp::presets`. Like the [preferences](preferences.md) and [games](games.md)
extensions, it is served by a node that keeps a program's data.

A **preset** is a named set of settings, with an optional picture of what they look like: a
player's saved look, say, which the program can put back in one step. A client saves each
preset under an identity of its own, lists them in the order they were made, reads one back
whole to apply it, renames it by saving it again, and deletes it. Applying a preset is the
client's: it reads the preset and writes its settings with `preferences/set`, so the node's
preferences stay the one record of what is in use.

The node keeps presets; it doesn't interpret them. It checks their shapes and sizes, not
whether their settings are ones its preferences accept today: a preset may outlive a setting,
or carry one a newer client added, and the client that applies it decides what to do with a
setting it doesn't know.

## Capability

Initialize's `capabilities` names the domain, with its contract:

```json
{"capabilities": {"presets": {"read": true, "write": true, "delete": true,
 "contract": "draft-1"}}}
```

`read` offers `presets/list` and `presets/get`, `write` offers `presets/save`, and `delete`
offers `presets/delete`. A missing switch is false. A client sends presets requests only to a
node whose `contract` is `draft-1`, and a node serving presets reads messages of at least
64 KiB (`limits.maxMessageBytes` of 65,536 or more), which the bounds below are made for. A
node without the domain answers them with Method not found (-32601), as CNP does for any
domain it doesn't serve.

## A preset

```json
{
  "id": "night-match-3f9a",
  "version": 4,
  "name": "Night match",
  "settings": {
    "board.theme": {"type": "text", "value": "night"},
    "light.level": {"type": "number", "value": 2000},
    "sound.moves": {"type": "boolean", "value": true}
  },
  "picture": {"mediaType": "image/jpeg", "data": "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBD"}
}
```

| Field | What it is | Bounds |
| --- | --- | --- |
| `id` | The preset's identity, chosen by the client and kept for the preset's life | 1–64 bytes: lowercase letters, digits, `-` |
| `version` | The client's count of this preset's saves, higher with every save | 1 to 2^53 − 1 |
| `name` | What the player calls it | 1–128 bytes, no control characters |
| `settings` | The settings it puts back: each a key and a typed value, written as `preferences/set` writes them | 1–128 settings; a key 1–128 bytes without control characters; a text value at most 128 bytes, a number finite |
| `picture` | Optional: what the settings look like, as an image | `mediaType` `image/jpeg` or `image/png`; `data` base64 ([RFC 4648], with padding) of at most 40,960 bytes |

The whole preset, as JSON, is at most 61,440 bytes, so that it and the envelope of a
`presets/get` answer fit a 64 KiB message. A preset outside these bounds is refused with
Invalid params (-32602), never trimmed. A client checks its preset before sending it, as the
node does on receiving it; a client whose picture is too large makes it smaller (a lower
JPEG quality), not the node. Unknown fields are ignored, as CNP ignores them everywhere.

A setting's key is the client's, as a preference's is; the node doesn't check it against its
preferences. The node checks only that the picture's data is base64 of no more than its
bound, not that it is an image.

[RFC 4648]: https://www.rfc-editor.org/rfc/rfc4648

## Requests

### `presets/save`

```json
{"preset": { ... a preset ... }}
```

Answers, after the commit, with what is now stored (a **summary**):

```json
{"id": "night-match-3f9a", "version": 4, "name": "Night match",
 "createdAt": "2026-12-02T19:05:12.123Z", "updatedAt": "2026-12-02T19:31:40.002Z"}
```

Versions make a save safe to repeat, as for a game:

| Stored | What the save does | Answer |
| --- | --- | --- |
| Nothing with this `id` | Stores the preset; `createdAt` and `updatedAt` are now | The new summary |
| A lower version | Replaces it whole; `updatedAt` is now, `createdAt` stays | The new summary |
| This version, the same preset | Nothing: an exact retry after a lost answer | The stored summary |
| This version, a different preset | Nothing | Error -32021 (version reused) |
| A higher version | Nothing | The stored summary, whose higher `version` tells the client that what is stored is newer than what it sent |

A save replaces the whole preset: a client that renames one, or saves new settings into it,
sends all of it again, its picture included, with a higher version.

Timestamps are the node's, in UTC, RFC 3339 with milliseconds. A success is sent only after
the change is durably committed, as for preferences. A lost connection leaves the outcome
uncertain: retry the exact save.

### `presets/list`

```json
{"limit": 50, "after": "opaque cursor"}
```

Each is optional: `limit` is 1–100 and 100 when missing, and `after` is the `next` of the page
before, passed back unchanged. Answers with the presets **in the order they were first
stored** (by `createdAt`, then `id`), as summaries, so a list a player sees doesn't reorder
when one preset is saved again or renamed:

```json
{"presets": [ ... summaries ... ], "next": "opaque cursor"}
```

`next` is missing on the last page. A cursor that isn't one the node gave is Invalid params.

### `presets/get`

```json
{"id": "night-match-3f9a"}
```

Answers with the preset as it was last saved, and its timestamps:

```json
{"preset": { ... a preset ... }, "createdAt": "2026-12-02T19:05:12.123Z",
 "updatedAt": "2026-12-02T19:31:40.002Z"}
```

An identity the node doesn't keep is error -32025 (not found).

### `presets/delete`

```json
{"id": "night-match-3f9a"}
```

For a node whose capability says `delete`. Deletes the preset and answers after the commit,
as a save does:

```json
{"id": "night-match-3f9a"}
```

An identity the node doesn't keep is -32025, so a client that retries after losing the
answer finds the preset gone and can take that as done. A save of the same identity
afterwards stores it again, as a new preset.

## Errors

| Error | Meaning | Client action |
| --- | --- | --- |
| -32602 | Invalid params: a preset, limit, cursor or identity out of bounds | Correct the request |
| -32013 | Busy: another storage request is active | Retry with backoff |
| -32021 | The version was already saved with a different preset | A programming error: save above the stored version, never over it |
| -32022 | Storage or I/O failed; the outcome can be uncertain | Keep the preset; retry the exact save |
| -32025 | No preset with that identity | Refresh the list; for a delete, it is already gone |
| -32800 | Cancelled before the commit | Nothing was saved by this attempt |

## Backups

A node that also serves the [backups extension](backups.md) keeps its presets in each backup,
beside its preferences and games, and a restore puts them back with the rest.

## Changes

Draft 1 grows only by optional fields and capabilities, which older nodes and clients ignore.

- 2026-12-02: draft 1.
