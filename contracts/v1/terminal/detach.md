# `detach.json`: leaving an attached session

What an attach client does around the detach key, `0x1d`. The client first writes a resize frame of `size` (columns, rows). Bytes are lower-case hex; frames are those of `pomar-terminal/v2`.

Each case:

- `before`: what the service does before the person types: `output` sends a data frame carrying `early`, which the client shows before going on.
- `typed`: what the person types, in one read; empty if they type nothing.
- `hold`: a write the service does not take for now: `typed` (the data frame's payload of what came before the key), `close` (the client's close frame), or `none`.
- `service`: what the service does, in order, once the held write is waiting (or at once when nothing is held): `output` (sends a data frame), `close` (sends a close frame), `hangup` (ends the stream), `most_of_bound` (waits until three quarters of the bound have passed since the key). Data frames sent here carry `late`.
- `released`: the held write is taken after those steps. Otherwise it is never taken, unless `close_releases`: closing the stream then frees it.
- `want.detached`: whether the client reports a detach. Either way it returns without an error.
- `want.shown`: the terminal output the client shows.
- `want.closed`: whether the client closes the stream.
- `want.sent`, where given: exactly the frames the client wrote, in order.

Rules:

- The detach key is never sent, and nothing after it in the same read is.
- The detach counts from the key, not from the end of any write: a service that ends the stream first doesn't turn it into the session's end.
- With a write released, the client returns only once it has written everything.
- Output arriving during the detach is read, so the service isn't left blocked, and is not shown.
- There is one bound, counted from the key: a stream that ends later within it doesn't start another.
- The client waits at most `bound_ms` from the key for its writes. Past that it closes the stream and returns, still reporting a detach; what was typed before the key may then be lost.

The Go implementation runs these in `internal/sessiond/contracts_test.go`, with a shorter bound.
