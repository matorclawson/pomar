# `session/calls.json`: a session client's JSON call

What a client of the session service does with the answer to one JSON call (`Client.Do`): the reply is turned into a result, or its absence into a refusal that says the effect is unknown.

`calls`: each case has the request (`method`, `path`, `body`, a JSON text or null), whether the caller gave somewhere to put the answer (`out`), the state of the `socket` (`ok`, `missing`, `not_listening` or `open_mode`, a socket anyone may use), and `service`, what the service does: `{"status", "body"}` answers with that status and body; `{"drop": true}` closes the connection without a reply; `{"short_body": true}` promises a body and ends the connection inside it. `headers` are added to the reply. `request`, when given, is what the service must have received. `want`, with `requests`, when given, the number of requests the service saw:

| result | when | also |
|---|---|---|
| `ok` | a status below 300 | `out`: the body, read into what the caller gave. A body that isn't JSON, with nowhere to put it, is still `ok` |
| `decode_error` | a status below 300 whose body isn't JSON, with somewhere to put it | |
| `refused` | a status of 300 or more | `status`, `kind`, `message`; `out` too, for `uncertain` |
| `no_reply` | the service never replied, or the reply was cut short | the request's effect is unknown: ask again with the same operation ID, never a new one |
| `no_service` | no socket, nothing listening, or a socket that fails the custody checks of `local/dial.json` | |

A refusal's `kind` and `message` are the body's `kind` and `error`. A body with a kind is that refusal. A body without one that reports an `outcome` (a send or stop that did something) is `uncertain`, its message the outcome and detail, and the caller's `out` is filled with the whole result, so a retry's replay of a partial result can be told to the operator. Any other body, or none, is `internal`, its message the status line. A redirect is not followed, even with a `Location` to go to: the service sees one request, and the answer is a refusal.

`timeouts`: the budget one call is given, in milliseconds. The default is 30000. This is the call's own budget, not its whole limit: the connection also carries a ceiling of 150000 for any call, which a send that waits longer than that would meet. A send that asks the service to wait (`ready_wait_ms` and `accept_wait_ms`) gets those waits plus a margin of 15000, which can be under the default.

## `session/view.json`: reading a session

What a client makes of the service's JSON for a session, as `show` and `ls` give it. Each case has the JSON text `input` and `want`: `fields`, the whole view (the host's own members, `agent` as an object, `held_operations` as a list of `{id, age_seconds}` or null, `exit_code` a number or null, `viewers` a list or null), and `rule` `bad_field` when a member doesn't fit.

The members are read as the meta messages are (`terminal/meta-decode.json`): names match by simple case folding, in `agent` too; a member nobody asked for is ignored; `null` leaves a text, count or object (`agent`) as it was, but clears an `exit_code` that was given and a list of `viewers` or `held_operations` that was given; an empty list is a list; a count must fit its width (`cols` and `rows` are 16 bits); a member that doesn't fit is refused and the rest is still read. An object given twice for `agent` is merged member by member.
