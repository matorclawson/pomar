# Contracts, version 1

Behaviour every implementation of Pomar must show, as data. A case never depends on message text: refusals are closed codes. A case changes only with the behaviour it states.

Bytes are written as a list of parts, joined in order. A part is a string of lower-case hex, or `{"repeat": "2e", "count": 32768}` for one byte repeated.

## `terminal/frames.json`: the terminal stream's frames

A frame is one type byte, a two-byte big-endian payload length, and the payload. Version 1 (`pomar-terminal/v1`) has `d` (terminal bytes, at most 32768), `r` (resize: columns 1 to 1000 and rows 1 to 500, two big-endian two-byte numbers) and `x` (close, no payload). Version 2 (`pomar-terminal/v2`) adds `n` (notice, at most 512) and `c`, `p`, `s` (control, presence, agent state: at most 4096, one JSON object starting at the first byte).

- `decode`: each reader named in `readers` (1, 2) reads one frame from `input`. `want` is the frame's `kind` and `payload`, or the `rule` that refuses it, and either way `left`, the bytes the reader leaves unread.
- `encode`: writing `kind` and `payload` gives `want.bytes`, or is refused by `want.rule`. The writer checks only the size.
- `writes`: writing `kind` and `payload` to a stream whose successive write calls take at most the counts in `takes`. `want.written` is all the stream took, with `want.rule` if the frame is refused. The writer makes exactly as many calls as there are counts.
- `messages`: writing `message` as a version 2 frame of `kind` gives exactly `want.bytes`, or is refused by `want.rule` with nothing written. The encoded JSON is bounded at 4096 bytes.

Rules:

| rule | meaning |
|---|---|
| `end` | the stream ended: nothing left, or a whole header with none of its payload |
| `truncated` | the stream ended inside a header or a payload |
| `too_large` | the length is over the bound for the type; refused before the payload is read |
| `unknown_type` | the version being read has no such type |
| `close_not_empty` | a close frame with a payload |
| `bad_resize` | a resize payload that isn't four bytes |
| `out_of_bounds` | a window size outside the bounds |
| `bad_meta` | a version 2 meta payload that isn't one JSON object |
| `short_write` | a write call took less than it was given; it isn't retried |

A type is judged after its payload is read, so an unknown type cut short is `truncated`; a length over 32768 is `too_large` for any type that has no smaller bound.

Some accepted cases are ones a stricter JSON library refuses (bytes that aren't UTF-8 inside a string, lone surrogate escapes, numbers no float holds, deep nesting). They state what the current reader does.

The Go implementation runs these in `internal/seatterm/contracts_test.go`, and
the Rust one in `rust/pomar-frame/tests/contracts.rs`.

## `terminal/meta-decode.json`: reading a meta frame's message

A version 2 meta frame's payload is one JSON object (see `bad_meta`). Each case here reads one into the message of its `kind` (`c` control, `p` presence, `s` agent state) from the JSON text `input`.

- `want.bytes` is the message that results, written as `messages` writes it: a member that is empty or zero is left out where the writer leaves it out, so `{}` and an explicit empty member read alike.
- `want.rule` is `bad_field` if a member's value doesn't fit its member (a number where text goes, a fraction or a negative or a too-large number where a count goes, quotes around a count). The members around the bad one are still read, and `bytes` shows them: the session service acts on a control request's `op` even when another member of the same frame is bad.

Names match by simple case folding, so the long s matches s, and a dash or an underscore is part of a name. A member that is given again takes the last value that fits, in the input's order, whatever case its name is in. A name nobody asked for is ignored. `null` leaves a text or count as it was, and empties a list. A list that is given again reuses the earlier slots by position, so a `null` or a misfit element keeps the earlier text, also from a slot past a shorter list given in between. Only `null`, or an empty list, starts the slots afresh. A lone surrogate escape reads as U+FFFD.

## `terminal/held.json`: what a terminal model holds between chunks

A program's output reaches the model in chunks that may end inside a character or a control sequence. After each chunk of a case, `want` gives `[n, ok]`: `n` is how many of the bytes fed so far are held unapplied, and `ok` is false when a snapshot followed by those bytes would not render the same screen (inside a string past 65536 bytes, which is passed on and never held, or when a control byte inside a held sequence has already acted). A client may write sequences of its own, such as a window title, only when `n` is 0 and `ok` is true.

A character is held from its lead byte (`C0` to `F7`) until a continuation byte completes it or makes it invalid. Any other byte ends the held fragment, and is then read as itself.

A control sequence is held to its final byte, which is looked at first. If the byte that takes it past 512 bytes is not a final byte, the sequence ends there: it is not carried out, though a control byte inside it may already have acted, the hold is cleared, and the bytes it gathered are passed on as they are. A cancel (`CAN`, `SUB`) ends it the same way.

A string (`ESC ]`, `ESC P`, `ESC X`, `ESC ^`, `ESC _`) is held to its end. While it is held, bell ends an `ESC ]` string only, and `ESC \` ends any; an `ESC` in it that isn't followed by a backslash ends it and starts a new sequence, and a cancel ends it. Those are checked before the size limit. Past 65536 bytes a string is passed on as it comes and never held: in that state bell ends a string of any kind, as do a cancel and `ESC \`, and an `ESC` followed by anything else ends it and starts a new sequence.
