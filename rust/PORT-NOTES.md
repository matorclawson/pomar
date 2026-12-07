# Portable port policy

The Rust contract adapter reads one JSON request per line. Its first operation,
`ports.validate`, implements the host-only TCP port policy. Host ports must be
unique. Distinct host ports may map to the same guest port. This adapter runs
offline and does not open any ports or change the running manager.

With the pinned Rust toolchain:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p pomar-contract
python3 scripts/check-cli-contract.py --ports-adapter rust/target/debug/pomar-contract
```

The checker compares the complete response stream byte for byte against the
checked-in contract. See [Pomar conformance](../contracts/README.md) for how
maintainers validate the same vectors against the independently pinned Go probe.

# Terminal frame codec

`pomar-frame` reads and writes the `pomar-terminal/v1` and `pomar-terminal/v2`
frames and writes the version 2 meta messages. It is a library: no running
process uses it, so there is nothing to switch or roll back yet. It does not
decode meta messages into their types.

As the reference does, the writer makes one call for the header and one for the
payload, and refuses a call that takes less than it was given. Whoever puts it
on a socket wraps the socket so that each call completes or fails.

A Rust string is always UTF-8, so a meta message with other bytes in a string
can be read as a frame but cannot be built for writing.

With the pinned Rust toolchain:

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-frame
```

# Terminal model: held bytes

`pomar-termstate` is the parser of the program's output, as far as the attach
client needs it: how many bytes are held unapplied after each chunk, and
whether the model is between characters and sequences, so a client may write
a window title. `contracts/v1/terminal/held.json` states it and the crate runs
all of its cases. It is a library with no caller yet. The emulator (grid,
replies, snapshots) is not ported.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-termstate
```

# Attach pump

`pomar-pump` carries a local terminal over an attach stream: the window size,
input, size changes and the session's screen, with the detach key and its
bounded shutdown. `contracts/v1/terminal/detach.json` states the detach; the
crate runs all of its cases. It is a library with no caller yet.

Everything of the reference's pump is ported. The presence, state and control
hooks get typed messages, and only those that read without a bad member; the
`safe` hook follows the output with `pomar-termstate`. The stream trait is the
seam for a socket: its calls must each take all they are given, and closing it
must wake a stuck read or write.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-pump
```

# Local socket dial

`pomar-local` dials an owner-only local socket as `localclient.Dial` does: custody before connecting (socket and directory owner and mode, no link, a socket and not a file), the kernel's peer user and the endpoint's identity after. `contracts/v1/local/dial.json` states the checks before connecting and the crate runs all of its cases; the peer check is not in the contract (it needs a service as another user). The path must be absolute, which the reference doesn't require. The peer check calls `getsockopt` through two declared `extern` functions, so the crate has no dependency beyond the standard library.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-local
```

On Linux the dialled socket is made close-on-exec by `socket` itself. macOS has no such flag, so there it is set by the next call; a process that forks and executes concurrently must hold its own lock around dialling for that interval.

# Session client: attach

`pomar-session` opens a session's terminal as `Client.Attach` and `AttachExpecting` do: it dials the service socket with `pomar-local`, speaks the small HTTP/1.1 of the session service by hand (a status line, headers, a body of fixed length, chunked or to the end, 4 KiB read at most), and returns a stream for `pomar-pump`. A client that names an expected session ID asks `GET /v1/capabilities` and attaches on the same connection, under one bound counted from its start; a service that does not answer yes gets no attach. `contracts/v1/session/attach-client.json` states it and the crate runs all 13 cases against a scripted service. The root must be an absolute path. Not ported: the rest of the session client (the JSON calls, `stop`, `send`, ...).

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-session
```

