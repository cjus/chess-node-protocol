# Games over CNP — draft 1

This is a **proposed CNP extension**, submitted for review alongside chessdb's implementation
and Solrac's game library (cjus/chessgui#173). It is not an accepted addition to upstream CNP.
It uses CNP 1.0's transport, lifecycle, envelopes and error codes unchanged; the typed Rust
markers and limits are `cnp::games`. Like the [preferences extension](preferences.md), it is
served by a node that keeps a program's data, such as chessdb, and its first client is
Solrac.

A client keeps a library of games in the node: it saves each game it plays under an identity
of its own, lists them newest first, and reads one back whole to replay it or carry on with it.
The node keeps no chess rules. A game travels as its PGN with the few facts a list shows beside
it, and the node checks their shapes and sizes, not their chess: the client is responsible for
the moves.

## Capability

Initialize's `capabilities` names the domain, with its contract:

```json
{"capabilities": {"games": {"read": true, "write": true, "search": true, "delete": true,
 "import": true, "source": true, "story": true, "filter": true, "contract": "draft-1"}}}
```

`read` offers `games/list` and `games/get`, `write` offers `games/save`, `search` says
that `games/list` takes a `query`, `delete` offers `games/delete`, `import` offers
`games/import`, `source` says that the node keeps a game's `source`, `story` that it keeps a game's `story`, and `filter` that `games/list` takes a `filter`. A missing switch is false: a node without `search` ignores
a query, as it ignores any unknown field, and lists every game, so a client sends a query only
to a node that searches; the same goes for a filter and `filter`. A client sends
games requests only to a node whose `contract` is `draft-1`, and a node serving games reads
messages of at least 64 KiB (`limits.maxMessageBytes` of 65,536 or more), which the bounds
below are made for. A node without the domain answers
them with Method not found (-32601), as CNP does for any domain it doesn't serve.

## A game

```json
{
  "id": "5f0c2a9e7b1d4c3a8e6f0b2d1c3a4e5f",
  "version": 12,
  "white": "Player",
  "black": "cb2026 0.1.0",
  "result": "*",
  "plies": 23,
  "pgn": "[Event \"Solrac game\"]\n[Date \"2026.10.24\"]\n...\n\n1. e4 e5 2. Nf3 Nc6 ... *\n",
  "players": {"white": "human", "black": "engine"},
  "clock": {"control": "5+3", "timesMs": [[300000, 300000], [300000, 300000], [298200, 300000]]}
}
```

| Field | What it is | Bounds |
| --- | --- | --- |
| `id` | The game's identity, chosen by the client and kept for the game's life | 1–64 bytes: lowercase letters, digits, `-` |
| `version` | The client's count of this game's saves, higher with every save | 1 to 2^53 − 1 |
| `white`, `black` | The players' names, as a list shows them | 1–128 bytes, no control characters |
| `result` | `1-0`, `0-1`, `1/2-1/2`, or `*` for a game not over | |
| `plies` | How many moves (plies) have been played | 0–1000 |
| `pgn` | The whole game in PGN | 1–32,768 bytes |
| `players` | Optional: who played each side, `human` or `engine` | |
| `clock` | Optional: the time control as the client writes it, and each side's time left in milliseconds in every position from the start | control 1–32 bytes; `plies` + 1 pairs; each at most 360,000,000 (100 hours) |
| `source` | Optional: the text the client read the game from, such as a PGN file's, unchanged | 1–32,768 bytes |
| `story` | Optional: a prose account of the game, kept beside it | See below |

A client that reads a game from a file, such as an imported PGN, may send that text as its
`source`, beside the `pgn` it writes. If the client's reader dropped something it didn't
understand (a variation, an annotation), the text is still kept, and a later reader can read
it again. A node whose capability says `source` keeps it as it came and gives it back with
`games/get`; it doesn't search it, and checks only its size. A node without `source` ignores
the field, as it ignores any unknown field. The source counts towards the game's size like
any other field, so a `pgn` and a `source` both near their bounds don't fit together: a
client sends the source only when the game still fits.

A client may keep a **story** of a game: a few passages of prose about it, each optionally about
one of its moves. The node keeps it as it came and gives it back with `games/get`, and checks
only its shape and size; a node whose capability says `story` keeps it, and a node without it
ignores the field, as it ignores any unknown field.

```json
{"story": {"key": "3f2a9c41d07be5a2", "author": "a model's name", "detail": "short",
 "passages": [{"text": "White got the better of the opening."},
              {"text": "On move 2, Black's pawn went to d6.", "at": 3}]}}
```

| Field | What it is | Bounds |
| --- | --- | --- |
| `key` | A fingerprint of what the client wrote the story from, as the client makes it. The node never reads it: the client compares it with the game it holds later, and a story whose key no longer matches is one the game has outgrown | 1–64 bytes, no control characters |
| `author` | What wrote the story, as the client names it | 1–128 bytes, no control characters |
| `detail` | How long it was asked to be, as the client writes it, like `short` | 1–32 bytes, no control characters |
| `passages` | The story in the order it is read | 1–64 passages, at most 12,288 bytes of `text` together |

A passage has a `text` of 1–2,048 bytes, and optionally `at`: the move it is about, as the
index of its ply, where 0 is the game's first move (White's), below the game's `plies`. A
passage with no `at` is about the game as a whole. A story is saved with its game: saving the
game again without it drops it, as it does any optional field, so a client that keeps a story
sends it with every save of the game it belongs to.

The whole game, as JSON, is at most 61,440 bytes, so that it and the envelope of a `games/get`
answer fit a 64 KiB message. A game outside these bounds is refused with Invalid params
(-32602), never trimmed. Unknown fields are ignored, as CNP ignores them everywhere.

## Requests

### `games/save`

```json
{"game": { ... a game ... }}
```

Answers, after the commit, with what is now stored (a **summary**):

```json
{"id": "5f0c2a9e7b1d4c3a8e6f0b2d1c3a4e5f", "version": 12, "white": "Player",
 "black": "cb2026 0.1.0", "result": "*", "plies": 23,
 "createdAt": "2026-10-24T14:05:12.123Z", "updatedAt": "2026-10-24T14:31:40.002Z"}
```

Versions make a save safe to repeat:

| Stored | What the save does | Answer |
| --- | --- | --- |
| Nothing with this `id` | Stores the game; `createdAt` and `updatedAt` are now | The new summary |
| A lower version | Replaces it; `updatedAt` is now, `createdAt` stays | The new summary |
| This version, the same game | Nothing: an exact retry after a lost answer | The stored summary |
| This version, a different game | Nothing | Error -32021 (version reused) |
| A higher version | Nothing | The stored summary, whose higher `version` tells the client that what is stored is newer than what it sent |

A client that finds its game older than what is stored, but knows its own is the one in play
(it has the board), saves again above the stored version.

Timestamps are the node's, in UTC, RFC 3339 with milliseconds. A success is sent only after
the change is durably committed, as for preferences. A lost connection leaves the outcome
uncertain: retry the exact save.

### `games/list`

```json
{"limit": 20, "after": "opaque cursor", "query": "carlsen 2019"}
```

Each is optional: `limit` is 1–100 and 20 when missing, `after` is the `next` of the page
before, passed back unchanged with the same query, and `query`, for a node that searches,
lists only the games that match it. Answers with the games the most recently changed first
(by `updatedAt`, then `id`), as summaries:

```json
{"games": [ ... summaries ... ], "next": "opaque cursor"}
```

`next` is missing on the last page. A cursor that isn't one the node gave is Invalid params.

A **query** is 1–128 bytes, with no control characters and at least one word (words are split
at whitespace). A game matches it when each word, ignoring case (Unicode's lowercase), is part
of White's or Black's name or of the value of one of the tag pairs that start its PGN, such as
`[Event "Rapid Open"]` or `[Date "2019.06.04"]` (`\"` and `\\` in a value read as `"` and `\`).
The moves, and their comments, aren't searched. A query out of bounds is Invalid params.
`cnp::games::matches` is the rule as code.

A **filter**, for a node that filters, lists only the games it keeps, with the query if there
is one too. Each field is optional, and a game is listed when it passes every one given:

```json
{"filter": {"side": "white", "outcome": "win", "fromYear": 1990, "toYear": 1999,
 "opening": "B9", "minOpponentRating": 2400}}
```

| Field | Keeps the games | Bounds |
| --- | --- | --- |
| `side` | where a person played this side: `white` or `black` | |
| `outcome` | that went this way for a person's side: `win`, `draw` or `loss` | |
| `fromYear`, `toYear` | played in this year or later, or earlier | 1–9999 |
| `opening` | of this opening (below) | 1–64 bytes, no control characters, a word |
| `minOpponentRating` | where a person's opponent was rated at least this | 1–4000 |

- **A person's side** is one whose `players` is `human`. `side`, `outcome` and
  `minOpponentRating` are about one such side, and a game passes them when one person's side
  passes all three given: it is `side`, the game went `outcome` for it (a game not over went
  no way), and its opponent's rating, the other side's `WhiteElo` or `BlackElo` tag read as a
  whole number, is at least `minOpponentRating`. A game without `players`, such as one read
  from a file, has no person's side, so a filter with any of the three leaves it out.
- **The year** is the four digits that start the `Date` tag. A game whose year isn't known
  (no tag, or `????`) is left out once `fromYear` or `toYear` is given.
- **`opening`** is either an ECO code or its start, a letter `A` to `E` and up to two digits
  (`B90`, `B9`, `C`), which the `ECO` tag must start with, ignoring case; or words, each of
  which, ignoring case, is part of the `Opening` or the `Variation` tag.

A filter out of bounds is Invalid params. `cnp::games::Filter::admits` is the rule as code.

### `games/get`

```json
{"id": "5f0c2a9e7b1d4c3a8e6f0b2d1c3a4e5f"}
```

Answers with the game as it was last saved, and its timestamps:

```json
{"game": { ... a game ... }, "createdAt": "2026-10-24T14:05:12.123Z",
 "updatedAt": "2026-10-24T14:31:40.002Z"}
```

An identity the node doesn't keep is error -32025 (not found).

### `games/delete`

```json
{"id": "5f0c2a9e7b1d4c3a8e6f0b2d1c3a4e5f"}
```

For a node whose capability says `delete`. Deletes the game, every version of it, and
answers after the commit, as a save does:

```json
{"id": "5f0c2a9e7b1d4c3a8e6f0b2d1c3a4e5f"}
```

An identity the node doesn't keep is -32025, so a client that retries after losing the
answer finds the game gone and can take that as done. A save of the same identity afterwards
stores it again, as a new game: a client deletes only a game it is no longer saving.

### `games/import`

```json
{"games": [{ ... a game ... }, { ... a game ... }]}
```

For a node whose capability says `import`. Saves every game in **one commit**, each as
`games/save` would, and answers after the commit with what it did with each, in the order
sent:

```json
{"games": ["saved", "kept", "saved"]}
```

| Answer | What happened |
| --- | --- |
| `saved` | Stored: nothing had this `id`, or a lower version did, which it replaced |
| `kept` | Nothing: this version of the same game, or a higher version, is stored |
| `refused` | Nothing: this version was saved with a different game (-32021, for a save) |

A batch is 1–100 games, no `id` twice, and its games together are at most 61,440 bytes as
JSON, each counted as for one game: so a batch fits the message one game does. A batch
outside these bounds, or with a game outside a game's, saves nothing: Invalid params
(-32602). A file of thousands of games is imported batch by batch, so a node commits once
a batch, not once a game (a durable commit waits for the disk). Repeating a batch is
harmless, as repeating a save is: after a lost answer, retry it exactly. `cnp::games::Batcher`
gathers a client's games into batches that keep within the bounds.

## Errors

| Error | Meaning | Client action |
| --- | --- | --- |
| -32602 | Invalid params: a game, batch, limit, cursor, query or identity out of bounds | Correct the request |
| -32013 | Busy: another storage request is active | Retry with backoff |
| -32021 | The version was already saved with a different game | A programming error: save above the stored version, never over it |
| -32022 | Storage or I/O failed; the outcome can be uncertain | Keep the game; retry the exact save |
| -32025 | No game with that identity | Refresh the list; for a delete, it is already gone |
| -32800 | Cancelled before the commit | Nothing was saved by this attempt |

## Changes

Draft 1 grows only by optional fields and capabilities, which older nodes and clients ignore.

- 2026-10-29: `source`, the text a game was read from, and the `source` capability
  (cjus/chessgui#232).

- 2026-12-14: `story`, a prose account of a game, and the `story` capability
  (cjus/chessgui#1470).

- 2026-12-16: `games/list`'s `filter`, by a person's side and how it went, the year, the
  opening and the opponent's rating, and the `filter` capability (cjus/chessgui#1571).

## Not in draft 1

Searching by moves or positions, and the positions of each game, are later work. A node that adds them adds methods or capabilities,
and an older client ignores them.
