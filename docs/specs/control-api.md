# Spec: Control API

- Status: Draft
- Owner crate(s): `rbs-api` (first slice implemented, see "Implementation status"), `rbs-api-ws` (WebSocket adapter implemented: loopback, and TLS for network access), `rbs-api-ipc` (local IPC adapter implemented and served by `rbs-app`)
- Related ADRs: [0008](../adr/0008-ui-as-api-client.md), [0013](../adr/0013-zero-cost-when-unused.md), [0021](../adr/0021-scene-collection-model.md), [0035](../adr/0035-meters-as-native-layers.md), [0044](../adr/0044-control-api-protocol-and-security.md), [0052](../adr/0052-ai-agent-control-through-mcp.md), [0102](../adr/0102-output-size-distinct-from-canvas.md)

## Purpose

The single way to control and observe the engine, used by the desktop UI, remote clients, CLI, Stream Deck and other hardware panels, scripts, user-built apps and tests.

Every method with its parameters, scope, effect and an example request is listed in the generated [command reference](../reference/control-api-commands.md) (also a searchable page on the site, `site/commands.html`). A test in `rbs-mcp` keeps it equal to the method table and the schemas.

## Shape

- **Commands** change state (add source, set transform, start stream). Commands that edit the scene collection go through its operations and the one shared user undo stack. Live actions (program switch, record and stream start/stop) and client-scoped `ui.*` commands are not put on the undo stack (see below, ADR-0021).
- **Queries** read state (scene document, devices, adapter capabilities, settings).
- **Events** stream changes and metrics to subscribers.
- The Rust `serde` types in `rbs-api` are the schema; every request, response and event type is `Serialize + Deserialize`. A JSON Schema document is generated from them, checked in, served by `api.describe`, and used to generate client libraries (TypeScript first).
- All requests, from every client and from the desktop UI, are applied one at a time on the control thread, through a `ControlTarget` trait the composition root implements. That thread owns the studio, the scene collection, recording profiles, output destinations and canvas settings.

## Layers

| Part | Crate | Depends on |
| --- | --- | --- |
| Types, JSON codec (behind `Codec`), session state machine, scopes, subscriptions, limits, `ControlTarget` and `ControlTransport` traits, API thread | `rbs-api` | `rbs-core`, `serde`, `serde_json`, `sha2`, `subtle`, `getrandom`; `schemars` only with the `schema` feature. No engine, adapter, network, IPC, async-runtime or UI crate |
| WebSocket transport, TLS | `rbs-api-ws` | `rbs-api`, `polling` (readiness), `httparse` (upgrade request), `sha1` (`Sec-WebSocket-Accept`); for network access (ADR-0046) `rustls` on the `ring` provider (no CMake, NASM or OpenSSL; `aws-lc-sys` and `openssl-sys` are banned in `deny.toml`), `rcgen` (the generated key and certificate), `socket2` (one dual-stack listener), `sha2` (key pin and fingerprint). Framing is its own (RFC 6455 server side), so a message over the limit can be skipped without buffering it and the connection kept; no async runtime |
| Local IPC transport (Unix domain socket, named pipe) and its blocking client | `rbs-api-ipc` | `rbs-api`, `libc` (Unix), `windows` (Windows) |
| In-process path for the desktop app | `rbs-api` (channel, no serialization) | - |
| Which transports run; the `ControlTarget` implementation | `rbs-app`, `rbs-cli` | everything |
| Remote control settings file (`remote-control.toml`: on or off, port, token hashes), the config directory and the `tokens.*` answers on that file, shared by the composition roots | `rbs-remote-settings` | `rbs-api`, `serde`, `toml`; no toolkit, engine or adapter crate |

`ControlTransport` adapters accept connections, exchange whole UTF-8 messages and report the peer: transport kind, loopback or not, whether the channel is TLS (`PeerInfo::secure`), `Origin` and `Host` headers when present, OS user for IPC. The inbox refuses a WebSocket peer that is neither loopback nor TLS (`Refused::Insecure`), whatever the adapter did. They run their own I/O and push `Connected`, `Message` and `Closed` events into a bounded inbox owned by `rbs-api`; `rbs-api` sends through a per-connection handle. Every adapter passes the transport conformance suite (`rbs_api::conformance`, feature `conformance`).

## Threads

| Thread | Exists | Does |
| --- | --- | --- |
| Adapter I/O | While its transport is on | Accept, read, write; pushes into the API inbox |
| API thread | While remote control is on or AI tools are started (ADR-0134); its transports start and stop separately: WebSocket while remote control is on, IPC while either is | Owns all sessions; handshake, auth, scopes, limits, queues; serializes each event once; sleeps on one wake primitive shared by the transport inbox, the response channel and the event slots, until the state machine's next deadline; no periodic wake-up |
| Sampling (on the API thread's deadline) | While a session subscribes to a latest-value topic | Reads levels and statistics at the requested rate from read-only, lock-free handles the composition root provides; never wakes the control thread. Levels come through one reading path shared with automation rules, each reader getting the peak since its own last read (ADR-0200 decision 8) |
| Control thread | Always (existing) | Applies requests from three queues (local UI and automation actions on its command channel, API) behind one wake-up, UI first; sends responses tagged with session and request ids, and fills per-state-key event slots; never blocks on API output |
| Automation thread | While an enabled automation rule has a trigger other than `manual` or an action that waits, and automation is not paused (ADR-0200 decision 2) | Runs the rules engine; sleeps on its input channel until the engine's next deadline, or until the next input; sends the actions it wants run to the control thread's command channel |

- The session logic is a pure state machine, `handle(event, now)` and `next_deadline()`, that tests drive directly with `TestClock` (ADR-0032); the API thread only wraps it.
- Adapters apply back-pressure per connection: a connection that has used its queue quota is not read until it drains, so one client cannot fill the transport inbox.
- Each session has at most one request in flight to the control thread and a bounded queue behind it; the API thread forwards from sessions in round-robin order. Responses on one connection come in request order, so a long command (for example `canvas.set`, which restarts the studio) delays that connection's later requests; while it runs on the single control thread, other sessions' and the UI's requests also wait for it. A dispatched command is never cancelled.
- Output from the control thread never blocks it and never loses a response. Responses go into their own channel sized by the number of requests that can be in flight: one per connection under the connection cap. A closed session's in-flight request stays counted, and its connection slot stays taken, until its response is drained and discarded. So a send cannot fail, whatever fills the transport inbox. Events go into per-state-key latest-value slots; a newer event replaces the older one. A single `events pending` flag replaces one message per write: the API thread atomically swaps it to clear before it reads the slots, and a writer that changes it from clear to set signals the wake primitive. The wake primitive is permit-based, so a signal sent before the API thread sleeps is not lost; pushes to the transport inbox and the response channel signal it the same way.
- Every state key has a change counter `seq` that the control thread increments on every change of that state, subscribed or not. It builds event payloads only for topics in a subscriber mask. The in-process UI is a permanent subscriber registered on the control thread and gets the same event types and `seq`. The API thread sets its sessions' mask bits before it forwards `events.subscribe`; the control thread answers with the `seq` read after that.
- The desktop UI's level meters and preview do not go through `rbs-api`: the local UI gets the shared meters (ADR-0035) and the preview endpoint as local-only attachments.

## Wire protocol

JSON-RPC 2.0 over UTF-8 JSON text messages. WebSocket subprotocol: `rbs.v<major>` (version 1: `rbs.v1`). A client that offers subprotocols must offer `rbs.v1` (the upgrade is refused otherwise); a client that offers none speaks version 1. Binary messages close the connection with 1003.

WebSocket close codes: 1001 when the server stops, 1009 for a message before authentication over the limit, and in the private range `handshake_timeout` 4001, `auth_failed` 4002, `unsupported_protocol` 4003, `too_many_connections` 4004, `revoked` 4005, `too_slow` 4006. The close frame's reason text is that name; AI tools stopping closes the AI tools token's sessions with 1001 and the text `ai_tools_stopped` (protocol 1.85). Protocol violations close with 1002 (1007 for text that is not UTF-8).

- **Request:** `{"jsonrpc":"2.0","id":7,"method":"record.start","params":{...}}`. Method names are `namespace.verb`.
- **Response:** `{"jsonrpc":"2.0","id":7,"result":{...}}` or `{"jsonrpc":"2.0","id":7,"error":{"code":-32010,"message":"...","data":{"kind":"scope_denied", ...}}}`. `data.kind` is the stable machine-readable error; `message` is for logs.
- **Event:** a notification `{"jsonrpc":"2.0","method":"event","params":{"topic":"record.state","seq":42,"data":{...}}}`.
- Batch requests are refused in version 1 (`batch_unsupported`).

### Local IPC

The same JSON-RPC messages over a local stream (`rbs-api-ipc`):

- **Endpoint.** Linux: `$XDG_RUNTIME_DIR/rbs/control.sock`; without it `/run/user/<uid>/rbs/control.sock` when that is a directory of the current user, else `/tmp/rbs-<uid>/control.sock`; macOS: `<per-user temporary folder>/rbs/control.sock`, the folder read from the OS (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, the folder a normal session's `TMPDIR` names), with `$TMPDIR` and then `/tmp/rbs-<uid>` only when the OS gives none. The server and every client must find the same endpoint whatever environment they were started with: MCP hosts start `rbs-mcp` with only a few variables (`HOME`, `PATH`, ...), and sandboxes or terminals may point `TMPDIR` elsewhere; Windows: the named pipe `\\.\pipe\rbs-control-<user SID>`. A client and a server of different versions can pick different Unix paths in two rare cases (Linux without `XDG_RUNTIME_DIR` but with `/run/user/<uid>`; macOS with a `TMPDIR` that differs from the OS folder); the client then reports "not running" and names the path it looked at. Server and client run from the same installation, one RBS at a time (ADR-0181). The Unix directory is made with mode 0700 and refused unless it is a real directory (not a symbolic link) owned by the current user that nobody else can enter; the socket is mode 0600. While serving, the server holds an advisory lock on `control.sock.lock` beside it: a second server is refused before it touches the socket file, and under the lock a socket file left by a process that ended is replaced. The pipe is created with a protected DACL that grants access to the current user's SID only, `PIPE_REJECT_REMOTE_CLIENTS`, and `FILE_FLAG_FIRST_PIPE_INSTANCE` for its first instance (a name someone else holds stops the server); one instance always waits, so the name stays the server's.
- **Peers.** The server asks the OS who the peer is (`SO_PEERCRED` on Linux, `getpeereid` on macOS and the BSDs; on Windows the user of the connection's own token, read while briefly impersonating the client at identification level, not looked up by process id) and closes the connection of any other user before it reaches the API. Every accepted peer is a same-user IPC peer, which `session.hello` authenticates with all scopes. The client checks the server the same way (Windows: the token user of the server process, found by `GetNamedPipeServerProcessId`; it opens the pipe with `SECURITY_IDENTIFICATION`, so the server can read its identity but not act as it). A Windows client whose pipe instances are all busy for a moment waits for one (`WaitNamedPipeW`) within its connect timeout and sends nothing to a server of another user.
- **Framing.** An accepted connection starts with the server's 4-byte preamble `RBS` `0x01` (framing version 1). Then each message in either direction is a 4-byte big-endian header, bit 31 clear and the low 31 bits the length, followed by that many bytes of UTF-8 text. A header with bit 31 set is a close frame: a big-endian `u16` code (the WebSocket close codes above; 1000 from a client closing normally) and up to 123 bytes of reason text. A connection refused at accept (connection cap) gets a close frame with 4004 instead of the preamble. A message over the connection's limit is skipped as it arrives and reported as `Oversized`; the connection keeps working. A message that is not UTF-8 ends the connection.
- **Threads.** One accept thread while serving, and a reader and a writer thread per connection, each blocked in the OS until there is work: no periodic wake-up. The reader stops reading a connection that used its inbox quota until the API thread drains it; output per connection is bounded (1 MiB, then `Full`, `Writable` when half has drained). A write that makes no progress for 10 s ends the connection, so a peer that stops reading cannot hold its slot. When the server closes a connection, what is queued and then the close frame are written, also while its reading is paused. On stop, the queued output is dropped, every connection gets its close frame (1001), and after one grace period for all of them (1 s) the streams are cut. The accept thread waits on the listener and a wake-up of its own, so stopping does not depend on the socket file.

### Handshake and authentication

1. Client: `session.hello {protocols: ["1.0"], client: {name, version}}`.
2. Server: `{protocol: "1.2", instance}`. Any `1.x` offer is accepted and the answer names the server's own minor version; a client checks it before calling methods added in a later minor (for example `stream.*`, added in 1.1, or the stream settings, added in 1.2). `instance` is a random id for this server run; `seq` counters restart with it.
3. Client: `session.authenticate {token}`.
4. Server: `{scopes, server: {name, version}}`, or `auth_failed` and close.

Until the `session.authenticate` answer arrives, the pre-authentication message limit (4 KiB) applies, so a client waits for it before sending larger requests. On IPC, a peer the OS identifies as the same user is authenticated by step 2, which then also returns its scopes. Since protocol 1.73 (ADR-0052): such a peer may still send `session.authenticate {token}` as its first request after `session.hello` (whose answer still reports all scopes); the session then has exactly the token's scopes for the rest of its life (narrowing, never widening), and the answer reports them (`scopes`; the token's permission, a new `irreversible` field, follows with the irreversible-actions permission). It is refused (`invalid_request`) once any other request was admitted, and a second time. A wrong token gets `auth_failed` and close; IPC has no back-off (the peer is the same user, the token has 256 bits). Revoking the token closes the session. Narrowing is voluntary: a peer that does not authenticate keeps all scopes. So an AI agent's `rbs-mcp` is limited by its own token on IPC too. Session tests on `TestClock` cover each case. Before authentication every other method returns `not_authenticated`. A connection that has not authenticated within the handshake timeout is closed. `auth_failed` is the same for an unknown and a wrong token.

**Tokens.** Text `rbs1_` followed by 64 lowercase hex digits (32 bytes of OS randomness). The server stores `SHA-256` of the token's UTF-8 bytes, as lowercase hex, and compares in constant time. Each token has a user-given name and scopes, is shown once at creation (UI or `rbs-cli token create`), and can be revoked; revoking closes its sessions.

Test vector: token `rbs1_000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f` is stored as `73aa00dce5b7afd18306d160c3de0e6e56db9ade3300340da67c2021c402f04b`.

**Channels.** A token is sent only over loopback, IPC, or TLS whose certificate the client verified (a CA or a pinned fingerprint). Client libraries must refuse to send it after a certificate mismatch. IPC peers are identified by the OS: a peer running as the same user is authenticated without a token.

### Scopes

| Scope | Allows | From |
| --- | --- | --- |
| `read` | Queries, `api.describe`, event subscriptions | Any authenticated peer |
| `control` | Scene and source changes, capture-target lists, mute and volume, transitions, program switch, record and stream start/stop with configured profiles and destinations, undo and redo, `ui.*` | Any authenticated peer |
| `admin` | Settings, explicit file paths and destinations (an explicit file is never overwritten; its path is logged) | Loopback and IPC; remote only with the separate "Allow remote admin" setting |
| `plugins` | Plugin and add-on management | Loopback and IPC only |
| `tokens` | Token management | Loopback and IPC only |

Every method declares one scope in the schema; where a parameter would need a different scope it is a separate method; a call outside the session's scopes returns `scope_denied`. A hardware panel token is `read` + `control`. The in-process UI and same-user IPC peers have all scopes.

Event topics declare a scope the same way: `settings.changed` carries recording folders, which only `admin` reads (`settings.get`), so subscribing to it needs `admin`; every other topic needs `read`.

### Subscriptions and events

- `events.subscribe {topics: [...], rates: {"audio.levels": 20}}` returns the current `seq` per state key; `events.unsubscribe`.
- State queries return `{seq: {state_key: n}, data}`, so a client knows which events its snapshot already includes and ignores events with an equal or lower `seq`.
- A state event carries the whole current state of its state key, never a delta, so a newer event replaces an older one without loss. Topics are kept small. A state key is a topic name plus an optional object id (for example one key per source); `seq`, coalescing and the `seq` maps in queries and `events.subscribe` use the state key, while subscriptions and the subscriber mask are per topic name. The first slice's topics have no object id: `source.changed` carries the whole program-scene source list. A client applies an event only when its `seq` is higher than what it holds; skipped `seq` values are normal and need no re-query.
- Sampling of a latest-value topic starts when `events.subscribe` is handled on the API thread, so a sample can arrive before the subscribe answer. Samples carry a per-server sample counter as `seq`, which has no entry in `seq` maps.
- State topics are sent when the state changes. Latest-value topics (`audio.levels`, `stats`) are sampled at the client's rate, capped (30 Hz levels, 1 Hz statistics in version 1), and coalesced per session.
- Each session's outgoing queue keeps only the latest event per state key, so it is bounded by the number of live state keys and cannot overflow. There is no `events.lost`.

### Versioning

Protocol version `major.minor`, independent of the `rbs-api` crate's semver. Minor: new methods, event topics, optional request fields, response fields, enum values in responses, error kinds. Major: removing or renaming anything, changing a type or meaning, a new required request field. Clients ignore unknown response fields and treat unknown enum values and error kinds generically. The server supports the current and the previous major for at least one release cycle (P9). A CI tool compares the generated schema with the checked-in one, classifies each difference, and fails unless the version bump matches. A new value of an existing request field, which an older server refuses with `invalid_params`, is minor too (ADR-0111): a client checks the protocol version before sending it. When such a value selects another answer shape, the method's answer schema becomes a `oneOf` of the shapes, selected by the request, and the classifier counts an added `oneOf` branch as minor. Exception (ADR-0098, owner-accepted): the preview outcome of `canvas.transition` is defined by the app's setting; protocol 1.31 documents its default change from swap to keep. Exception (ADR-0151 decision 7, owner-accepted): what leaving studio mode does to a held scene changes in protocol 1.92, a minor version. Exception (ADR-0153 decision 5, owner-accepted): from protocol 1.97 the collection's transition `kind` applies only in studio mode; outside it a program change uses `direct_kind` (default Move), a minor version.

Exception (ADR-0205 decision 11, owner-approved 2026-11-28): from protocol 1.121 a `guest.share` without `video` sends the canvas's size (up to 4K) instead of 1280x720.

Exception (ADR-0186, owner-approved): from protocol 1.111 `group.create`
refuses regrouping and expands uniquely placed companion sounds, and a new
companion add is refused when the picture source has multiple placements.
Exception (ADR-0188, owner-approved): from protocol 1.111 scenes cannot be
placed inside other scenes.

## Exposure and limits

- Off by default. When off, no server exists: no thread, socket, timer or event buffer (ADR-0013 rule 1).
- On: WebSocket binds to loopback. Network access is a separate setting; the app shows when RBS is reachable from the network. Non-loopback connections require TLS.
- Before the WebSocket upgrade completes: a request with an `Origin` header (including `Origin: null`) is refused unless the origin is on the user's allow list (`null` can never be added to it); the `Host` header must be a loopback name or address, a configured host name, an address the server is bound to, or the local address the connection was accepted on; an unspecified address (`0.0.0.0`, `[::]`) never matches.
- IPC endpoint: current user only. Unix: socket mode 0600 in a user-private directory. Windows: named pipe with a DACL for the current user's SID and `PIPE_REJECT_REMOTE_CLIENTS`.
- Caps: total connections, pending handshakes, connections per peer address (not applied on loopback, where every client shares one address). Pre-authentication messages are small (4 KiB). Repeated `auth_failed` delays further attempts with growing back-off: per connection on loopback, per peer address otherwise.
- Per session: maximum message size, request rate, queue length (`busy` when full).
- Responses come in request order, with one exception: refusals that protect the server are sent at once and can overtake the answer to an earlier request still in flight, because queueing them would make the queue unbounded. They are `busy`, `rate_limited`, `message_too_large`, and errors for messages whose request id cannot be read (answered with `"id": null`). Every other answer, including `scope_denied` and decoding errors that carry an id, waits its turn.
- Before authentication the server reveals only the handshake: a message naming any other method, known or not, gets `not_authenticated`, without the method list or parameter details.
- Transports read at most the connection's current message limit (4 KiB before authentication) and report a longer message instead of buffering it, so unauthenticated peers cannot make the server hold large messages.
- The pending-handshake cap counts and refuses only non-loopback peers, and the last slots of the connection cap are reserved for loopback and IPC peers, so remote clients, even a flood of connections the server refuses, cannot lock out local clients.
- Per-address caps and back-off group IPv6 addresses by their /64 prefix.
- Changing a token's name or scopes, or revoking it, closes its sessions; the client reconnects with what the token allows now.
- A peer that does not read its answers is closed once more than a limit of answers wait for it (events do not count: only the latest per state key waits).

Version 1 limits (from the first implementation, `rbs_api::Limits::default`):

| Limit | Value |
| --- | --- |
| Connections (including closed ones whose request is still in flight) | 64 |
| Pending handshakes (non-loopback peers) | 16 |
| Connection slots only loopback and IPC peers can take | 8 of the 64 |
| Connections per non-loopback address (IPv6: per /64) | 8 |
| Handshake timeout (connect to authenticated) | 10 s |
| Message size before / after authentication | 4 KiB / 1 MiB |
| Request rate per session | 50 per second, bursts of 100 |
| Requests queued behind the one in flight | 16 |
| Answers waiting for a peer that does not read | 64 |
| Unread messages per connection in the transport inbox | 8 |
| Authentication back-off per non-loopback address | 500 ms after the first failure, doubling, at most 30 s; forgotten 30 s after its delay ends; 1024 addresses remembered; an attempt released after its delay waits again if another attempt from the address failed meanwhile |
- Connections, authentication failures and `admin`, `plugins` and `tokens` calls are logged with the token name.

## Zero cost

| State | Cost |
| --- | --- |
| Installed (setting off) | None: server not constructed |
| Standby (on, no session) | Adapter accept and the API thread asleep on its wake primitive; no wake-ups, no event production |
| Active (sessions) | Events produced on the control thread only for subscribed topics, on state change; sampling only while a latest-value topic is subscribed. Nothing in `Node::process`, audio callbacks or the render tick |

## Errors

`error.data.kind` is stable; codes are fixed so clients that only read `code` still work.

**Message ids (protocol 1.135, [ADR-0215](../adr/0215-message-ids-for-text-from-the-host.md)).** A refusal the studio host words for a person also carries `error.data.text`: `{ "id": "<message id>", "args": { "<name>": <value> } }`, the message the window renders, beside `error.message`, which stays its English rendering. Ids are stable (`scene.not-found`); names, shortcuts, paths, details and decimals are strings (a decimal keeps its shown decimals, `"12.50"`), whole numbers, counts, milliseconds and byte sizes are numbers, and a nested message is the same object. The member is optional: errors made outside the studio host have none, and a client then shows `error.message`; the text of another crate's error that has no message of its own yet travels as `general.error-detail` with its English words. It sits beside the other `data` members and never replaces one; `text` is reserved (`ApiError::with_data` drops a caller's `text`). Arguments are never logged and never hold a secret. An id a client does not know is shown as `error.message`. Older servers send no `text`; older clients ignore it.

| Kind | Code | Meaning |
| --- | --- | --- |
| `parse_error` | -32700 | Not JSON |
| `invalid_request` | -32600 | Not a JSON-RPC 2.0 request (no integer or string `id`, wrong `jsonrpc`), or a handshake method after authentication |
| `method_not_found` | -32601 | Unknown method |
| `invalid_params` | -32602 | Parameters do not match the method's schema; `params` must be an object or absent |
| `internal` | -32603 | Server bug |
| `not_authenticated` | -32001 | Method before authentication |
| `auth_failed` | -32002 | Unknown or wrong token |
| `unsupported_protocol` | -32003 | No common protocol major |
| `scope_denied` | -32010 | Scope missing |
| `not_permitted` | -32012 | The token lacks the irreversible-actions permission (protocol 1.76, ADR-0052); `data.reason` is `irreversible` (1.76), `on_air` (1.78), `network` (1.79), `scopes` (1.80, `tokens.create`) |
| `busy` | -32020 | Request queue full |
| `rate_limited` | -32021 | Request rate exceeded (also `marker.add` above its own rate, protocol 1.50) |
| `message_too_large` | -32022 | Message over the size limit |
| `batch_unsupported` | -32023 | JSON array of requests |
| `not_found` | -32030 | Object does not exist |
| `conflict` | -32031 | Conflicts with the current state (for example a recording runs) |
| `undo_conflict` | -32032 | Undo record used out of order |
| `file_exists` | -32033 | Explicit file exists |
| `failed` | -32040 | Valid but could not be carried out |
| `forbidden` | -32011 | The API may not do this whatever the token's scope (protocol 1.75: a text source's `file`) |
| `not_ready` | -32024 | Being prepared; ask again shortly (protocol 1.75: `text.fonts` before the first font list) |

## API parity (ADR-0052)

Everything a user can do in the desktop app must be doable through this API, with the same validation and undo behaviour, except what is kept for the local user: entering the stream server and key, the remote control and network access settings, turning the irreversible-actions permission on for an existing token, and adding, removing and choosing the format of the virtual camera (protocol 1.12), and the operating system's permission prompts. Besides these, the window has commands that are not user actions on the studio ([ADR-0163](../adr/0163-one-command-path-for-the-window-and-the-api.md) decision 6): opening, closing and feeding its own views (Source settings, thumbnails, projector and Interact windows), the value a slider shows while it is dragged, and telling the control thread a setting the window saved that this API changes with `settings.set` or `collection.switch`. The U20 test allows exactly these; a PR that adds a UI action adds its request. Planned additions, each a minor version with its own spec change:

- `profile.*` and `collection.*` for output profiles and scene collections (ADR-0051): list and switch are in protocol 1.4 (below); get, create, rename, duplicate, delete, import and export follow. None of them sets or reveals a stream server: `profile.import` drops the imported file's server and `profile.export` leaves it out. Exports to a path that exists are refused with `file_exists`; an import error gives the error kind, line and column, never text from the file.
- `scene.*`, `canvas.*` and the remaining `source.*` methods for the scene model's operations.
- `edit.apply {label, operations}` (`control`): a list of undoable scene operations only, applied all or none, recorded as one undo step named `label`. Built in protocol 1.164 ([scenes](control-api/scenes.md#protocol-1164-several-edits-as-one-undo-step-editapply-adr-0052-decision-7-adr-0268), ADR-0268): an operation is a request of a fixed list of undoable scene methods in its wire form, so the list is checked as a whole by applying it to the collection and putting everything back when one operation is refused.
- An `effect` per method in the schema: `read`, `edit` (undoable, or reversed by another call with nothing lost, or only adds a new file and never replaces one: `project.export`, `replay.save`; owner 2026-11-15; or only adds an add-on version and never removes or replaces one with a marker: `addon.install`, ADR-0145), `live` (record, stream and virtual camera start and stop, `profile.switch`) or `destructive` (removes something outside the undo history). Clients such as `rbs-mcp` ([MCP server spec](mcp-server.md)) turn it into tool annotations; a client treats a missing or unknown effect as `destructive`.
- A per-token permission, "Allow actions that cannot be undone". Without it, `live` and `destructive` methods, `edit` methods (undo, redo, program switch and `collection.switch` included) that change what is on air (for a canvas with any active output: its format, everything reachable from its program scene, shared sources and filters included, and its audio mix), adding or re-addressing a source of a type that opens network connections, and any location field (paths and URLs in source settings, recording folders, `record.start_to_file`, import and export paths; marked in the schema) whose value is not a local absolute file system path (URL schemes, UNC and `\\?\UNC` paths, device paths), are refused; a source type that does not declare itself local-only, with its location fields, counts as network with a new error kind `not_permitted` (code -32012, `data.reason` `irreversible`, `on_air` or `network`). A token store entry without the field has it, so existing tokens and same-user IPC peers keep today's behaviour; `tokens.create` takes an optional `irreversible` (default `true` when the caller holds the permission) and never gives more scopes or permission than the caller holds (`not_permitted`). `settings.set` is `edit`; its `canvas` field gets the on-air check. `ControlTarget::handle` receives the caller context (token name or a fixed label, and the permission).
- An audit record, with the caller label, for every `live` and `destructive` call and every `not_permitted` refusal, written on the API thread.
- The scopes and effects of `profile.*` and `collection.*` are listed in ADR-0052 decision 1.

## Initial method set (version 1, first slice)

The first slice covers what the desktop app does today; the full catalogue follows the scene-model operations.

The methods are listed by namespace, each part with its table, the details of its features and its protocol notes:

- [Scenes, canvases and transitions](control-api/scenes.md): `scene.*`, `canvas.*` (studio mode, the vertical canvas, the T-bar) and `collection.*` (transitions, glide, stinger).
- [Items, groups and looks](control-api/items.md): `item.*`, `area.*`, `group.*`, `global.*` and `look.*`: where a source sits on a canvas and how it looks there.
- [Sources and filters](control-api/sources.md): `source.*`, `filter.*`, `sync.*` and the methods of single source types (media, browser, text, add-ons).
- [Recording, settings and profiles](control-api/recording.md): `record.*`, `replay.*`, `screenshot.*`, `marker.*`, `project.*`, `calibration.*`, `profile.*` and `settings.*`.
- [Streaming, monitor and audio](control-api/streaming.md): `stream.*`, `output.*`, `vcam.*`, `monitor.*`, `loudness.*` and the audio buses.
- [Guests](control-api/guests.md): guest shares, guest sources, pairing and the return sound.
- [Clients, sessions and the window](control-api/clients.md): `session.*`, `api.*`, `studio.*`, `events.*`, `tokens.*`, the client-scoped `ui.*` commands and `automation.*`.

A new method gets its row and its protocol note in the part of its namespace.

## Client-scoped UI commands

Described in [Clients, sessions and the window](control-api/clients.md#client-scoped-ui-commands).

## Undo

One user undo stack for the scene collection, shared by all clients. `edit.undo` from a panel can undo the desktop user's last edit, as in a shared document. An undo record used out of order returns `undo_conflict`. `edit.undo` with nothing to undo returns `conflict`, and so does `edit.redo` with nothing to redo. A step is one user action (in `rbs-app`: adding, deleting, a layer move, a source box, a style, a crop, showing or hiding, locking or unlocking an item, renaming a source, adding, removing or renaming a scene; all the boxes of one drag on the picture panel are one step); leaving studio mode while the program is held is a step too (ADR-0151); a new edit clears what is left to redo. `rbs-app` keeps at least 100 steps and clears the history when the canvas changes. Switching the program scene and a source's volume and mute are live actions and never on the stack (ADR-0059), and the history is kept across scene switches. The serialisable operation type joins the schema as a minor addition with the scene document format ADR.

## Compatibility

An OBS WebSocket (v5) compatibility layer (subset) is a separate optional adapter crate that speaks that protocol on its own endpoint and turns its calls into `rbs-api` requests in process, so existing Stream Deck and remote tools can work with RBS. It follows the same channel rules. obs-websocket authenticates with a salted password challenge, which the token store cannot answer, so the adapter keeps its own secret store, decided in its own review; each entry carries scopes applied the same way, and the remote limits on `admin`, `plugins` and `tokens` apply unchanged. Packaging it as a plugin waits for a plugin SDK host call that submits requests (plugin SDK spec, own review).

## Tests

- Transport conformance suite: framing, size limits, close reasons, peer information, Origin and Host cases (`null`, allow list, IP literals), upgrade refused before completion.
- Session state machine tests on `TestClock`: handshake timeout, IPC same-user handshake, auth success, uniform failure, token test vector, scopes, remote refusal of `admin`/`plugins`/`tokens`, connection and handshake caps, back-off, pre-auth size, rate limit, `busy`, round-robin fairness, UI priority, per-connection back-pressure, control thread never blocked by API output, responses and events delivered while the transport inbox is full, no response lost under an event flood or with a session closed while its request is in flight, an event written while the API thread drains the slots, event coalescing per state key, `seq` across subscribe, `seq` and instance id.
- JSON round-trip test of every request, response and event type.
- The wire decoder's complete derived method list equals the unique `METHODS` catalog, independent of the manually constructed request fixtures; new methods cannot bypass discovery.
- Schema snapshot test with difference classification.
- U20 test: every desktop UI command maps to a control API method. Registry entries: `rbs-app/tests/all/command_registry.rs`. The window's other commands (ADR-0163): `Command::path` in `rbs-studio-host` classifies each, a unit test caps the count of each kind and checks the named methods exist, and `tests/studio/command_path.rs` checks that the window's API calls answer as asked, that views and previews change no studio state, and that a translating command runs only its declared methods.
- Idle-cost check: off starts no thread; on without a session has no wake-ups and produces no events (thread count and wake-ups, performance budgets spec).

## Implementation status

Described in [Implementation status](control-api/implementation-status.md).

## Open questions

- Preview transport for remote clients: UI rule U5 requires a reduced-rate encoded preview for remote panels; WebRTC from the engine is the candidate.
- Stable addressing for layout commands. `rbs_ui::LayoutCommand` addresses windows and tab stacks by index, which shifts after each change; it is internal to the desktop shell. The `ui.*` commands for remote callers address panels by panel id (open, close, float, dock, move to an edge) and need stable window ids before they can target a window or stack.
- TLS certificates for network access: decided in [ADR-0046](../adr/0046-network-access-over-tls.md) (a generated key the client pins, or the user's own certificate; one port with TLS detected per connection); channel binding (RFC 9266) if pinning proves insufficient.
