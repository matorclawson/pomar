# Durable session-log contract

[The two session-log cases](session-log-cases.json) exercise binary paging
after restart and name reuse without losing access to the original log.
Each case uses its own private store. The writer exits before the reader
opens that same store.

The `pomar.operator-contract/v1` envelope identifies the
`session-log-pages-v1` fixture. Each ordered step contains an operation, its
input and the exact expected reply. A reply has `status: "ok"` with a
`data` object, or `status: "error"` with a structured `code`.

- `session.record_bytes` starts a synthetic session under the supplied
  name and emits the decoded base64 bytes without a newline. Verify the raw
  log before reporting success. The fixture records the returned immutable
  ID under the supplied label. Each label binds a distinct ID. The all-zero
  ID used in the missing-log case is absent from the fixture.
- `session.log_page` selects a log by name, by a fixture label, or by a literal
  immutable ID. A name uses `GET /v1/sessions/{name}/logs`. A label or
  literal ID uses `GET /v1/sessions/by-id/{id}/logs`. Pass the query values
  through as strings. An omitted or empty limit defaults to 1 MiB. A positive
  limit above 1 MiB is clamped. The size header still reports the whole file,
  and the truncation header records whether bytes remain after this page.
- For a successful page, base64-encode the raw body. Read the offset and
  size from `X-Pomar-Log-From` and `X-Pomar-Log-Size` as integers, and
  `X-Pomar-Log-Truncated` as a Boolean. HTTP 400 with kind `usage` maps
  to `invalid_request`. HTTP 404 with kind `not_found` maps to
  `not_found`. Diagnostic wording may vary.

The store holds raw bytes in `logs/<immutable-id>.log`. The label file
contains fixture metadata only. After restart the old name is absent. If
a replacement takes the name, the name resolves to its log and the old
immutable ID still resolves to the original log.

Both Go-to-Rust and Rust-to-Go runs must use bytes written and read by the
respective implementations. An implementation swap also requires separate
proof for live-session handover, single-writer transfer and rollback under
load. This contract covers the durable store behavior.
