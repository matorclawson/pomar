# `local/dial.json`: dialling a local socket

A client of a local service (the session service, the manager) connects only to an endpoint that is its own, private and not redirected. The checks come before anything is sent. Each case builds a directory (`parent`) holding a socket (`socket`) and dials it as the current user (`uid` `self`) or as if another user were expected (`other`).

- `parent`: `mode` (octal) of the directory the socket is in; `link` is true if that directory is reached through a symbolic link.
- `socket`: `kind` is `socket`, `file` (a regular file), `link` (a symbolic link to a socket) or `missing`; `mode` is its permissions; `listening` is whether a service accepts on it.
- `want`: `ok`, or the refusal's closed code:

| code | meaning |
|---|---|
| `custody_unavailable` | the socket or its directory can't be examined, or the directory is reached through a link |
| `ownership_or_privacy` | the socket isn't a socket, isn't owned by the expected user, or others may read, write or run it, or its directory is owned by another user or writable by the group or others |
| `connect_failed` | the endpoint is in order but the connection fails |

A refusal comes before any connection is made, except `connect_failed`. After connecting, the client reads the kernel's record of who is at the other end and refuses anything but the expected user, and checks that the endpoint is still the same file; those aren't stated here.
