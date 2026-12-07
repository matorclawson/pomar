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

Not ported yet: typed decoding of presence, state and control messages (the
hooks get the JSON object; `pomar_frame::read_presence` and its siblings read
it). The `safe` hook follows the output with `pomar-termstate`. The stream trait is the seam for a socket: its calls must each take
all they are given, and closing it must wake a stuck read or write.

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p pomar-pump
```
