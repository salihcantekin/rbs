# Spec: MCP server for AI agents

- Status: Draft
- Owner crate(s): `rbs-mcp`
- Related ADRs: [0044](../adr/0044-control-api-protocol-and-security.md), [0046](../adr/0046-network-access-over-tls.md), [0051](../adr/0051-user-data-profiles-and-scene-collections.md), [0052](../adr/0052-ai-agent-control-through-mcp.md), [0134](../adr/0134-ai-tools-settings-page.md)

## Purpose

Let AI agents (any Model Context Protocol client) operate RBS: read state, edit scenes, sources, profiles and scene collections, and start or stop recordings and streams, with exactly the rights of the agent's own control API token.

## Scope

In scope: the `rbs-mcp` program, its tools, prompts and resources, how it authenticates and what it never exposes.

Out of scope: the control API itself ([control API spec](control-api.md)), agent applications, and MCP over HTTP and RBS on another computer (each needs its own review, ADR-0052 decision 2).

## Contract

### Process and connection

- `rbs-mcp` is started by the agent application and speaks MCP over stdio. It connects to the RBS of the current user over local IPC (`rbs-api-ipc` client) and ends when stdin closes.
- It sends `session.hello`, checks the protocol version it needs (1.73 or newer, which narrows a same-user IPC session to a token), then `session.authenticate {token}`. The token comes from `--token-file <path>` when given, otherwise from the `RBS_TOKEN` environment variable when set, otherwise from the default file `agent-token` in the config directory (ADR-0134 decision 4: an explicit file wins, so a stray environment variable cannot defeat a rotation; the line the AI tools page generates always passes `--token-file`). On Unix a file other users can read is refused; on Windows RBS writes it with an access list for the user and the system only, as for `remote-control.toml`, and the reader does not check it yet. There is no command-line option for the token itself. The file is opened only to read it and closed at once (on Windows shared for delete, so RBS can replace it), and read again on every connection, so "New token" needs no restart of the AI tool.
- The session has exactly the token's scopes and permissions, also on IPC (control API spec, "Handshake and authentication"). `rbs-mcp` fails closed: it sends nothing after `session.hello` until the `session.authenticate` answer arrives; the server's protocol minor must support narrowing and that call must succeed (an older server's "already authenticated" refusal is a failure); tools are built only from the scopes and `irreversible` in that answer.
- **Hint state** (ADR-0134 decision 6). When IPC is unreachable (RBS is not running, or AI tools are stopped while remote control is off), the token file is missing or holds no token, or authentication answers `auth_failed` or `not_permitted` with `data.reason: "ai_tools_off"`, `rbs-mcp` keeps running and lists only `studio_summary`, which answers "RBS is not connected. Open RBS and press Start in Settings, AI tools." followed by "Reason: <why>." (the failed step: the endpoint it looked at and the OS error, a missing or unreadable token file, a refused token; never the token itself). No RBS tool is listed and nothing else is sent. It tries again on a `tools/list` or `tools/call`, at most once every 2 seconds (an injected clock in tests), so an AI tool's loop cannot flood the audit log. When a later handshake succeeds it reads `api.describe` again and sends `notifications/tools/list_changed`; a lost connection goes back to the hint state and sends it too.
- Only a server older than narrowing ends `rbs-mcp` with a non-zero exit and the reason on stderr (protocol older than 1.73, or the "already authenticated" refusal).
- **MCP library.** None: MCP over stdio is a handful of JSON-RPC messages, written on `serde_json`, which the workspace has. The official Rust SDK needs an async runtime, which a blocking program serving one request at a time does not. MCP versions `2025-06-18`, `2025-03-26` and `2024-11-05` are answered (the client's when it asks for one of them).

### Tools

- For a method whose server advertises both typed schema documents, `rbs-mcp` uses
  that server's `input_schema` as MCP `inputSchema` and derives an MCP `outputSchema`
  where supported (see "Output schema limit"). It does not merge typed schemas with the
  older spec-derived approximation. For methods without typed metadata (including
  older servers), the existing spec-derived input fallback remains explicitly
  incomplete, and `outputSchema` is omitted. Invalid or incomplete typed metadata
  refuses the catalog rather than advertising a misleading schema. Each schema is
  validated against its JSON Schema meta-schema, limited to 64 KiB and 64 levels,
  and may reference only resolvable local JSON pointers. `$id`, dynamic and recursive
  references are refused; no external schema is fetched.
- **Default tools (ADR-0196).** Unless `--tools` says otherwise, `rbs-mcp` lists only the task tools (`studio_summary`, and `scene_build` when the session may send `edit.apply`) and five fixed tools, so `tools/list` stays small whatever the catalog holds. `api_index { namespace? }` lists namespaces with method counts, or one namespace's methods with a one-line description, the effect and the call tool. `api_schema { methods }` (1 to 16 names) returns each method's description, effect, call tool, input schema and output schema, loading them with `api.describe { detail: "schemas", methods }` and keeping them for the connection (dropped on reconnect). `api_read`, `api_edit` and `api_live` each take `{ method, params? }` and call a method whose effect is `read`, `edit`, or `live`, `destructive` or missing; the tool of an effect class is listed only when the session may call a method of it, and `api_live` only with the irreversible-actions permission. Every tool sees only the methods a generated tool would: never-offered namespaces and methods, the token's scopes and the permission are checked first and a method that fails them is answered exactly like a method that does not exist, so no error confirms a hidden method; only then is the effect class checked and the right tool named. Results, errors and annotations are those of generated tools (`api_edit` and `api_live` carry `openWorldHint`).
- **Generated tools** (`--tools`). One per method that the connected server's `api.describe` lists and the session's scopes allow, except `session.*`, `tokens.*`, `events.*`, plugin methods, `edit.undo` and `edit.redo` (the undo stack is shared with the user). `api.describe` is authoritative: the server builds its method list from `rbs-api::request::METHODS`, and `rbs-mcp` does not intersect it with a list compiled into the client. Their descriptions and schemas contain no text from state or plugins. Name: the method with `.` replaced by `_` (`source.add` becomes `source_add`). Descriptions come from the control API spec compiled into `rbs-mcp`: the purpose cell of the method's table row (else the sentence of its first mention). When typed schemas are absent, the fallback input schema comes from the spec's parameter names (`method {a, b?}`), each a property of any type, required unless marked `?`; a method written without braces gets an open object, and the API checks the parameters. A method absent from this client's spec gets a generic description and an open object fallback. This fallback is not type-accurate; serving descriptions from `api.describe` remains a follow-up. Result: the method's answer as JSON (`structuredContent`, wrapped as `{result}` when it is not an object), and the same JSON as text.
- **Catalog safety.** An invalid or ambiguous tool name, including a collision with a task tool (`studio_summary`, `scene_build`), refuses the connection and leaves the server in its hint state, with the reason on stderr; `studio_summary` returns a tool error directing the user to the diagnostics, not the Start hint. A missing or unknown scope does not expose a tool; methods requiring `plugins` or `tokens` are never offered even under another namespace. Missing or unknown effects are destructive. These scope and effect checks also apply to every request made by `studio_summary`. A method unknown to this client's build gets the conservative `openWorldHint: true`; its description is generic and any server schema is validated as above. This relies on the control API's contract that `api.describe` contains built-in methods only, not plugin-supplied methods or state-derived text.
- **Output schema limit.** MCP publishes object-root result schemas unchanged. For the supported nullable-object shape, it also publishes an object-root schema matching structured output: objects are unchanged and `null` is wrapped as `{result: null}`. Other non-object result schemas are omitted rather than advertised inaccurately. The control API still exposes the original result schema.
- **Annotations** from the method's `effect`: `read` sets `readOnlyHint: true`; `edit` sets `readOnlyHint: false, destructiveHint: false`; `live` and `destructive` set `destructiveHint: true`. `settings.set` conservatively sets `destructiveHint: true`: its canvas parameter has a live effect even though other settings are edits. Methods that may reach the network set `openWorldHint: true`. A missing or unknown effect is handled as `destructive`. Tools whose effect the token's permissions do not allow (ADR-0052 decision 4) are not listed; parameter-dependent permission checks also remain enforced by the API on each call.
- **Options.** `--tools <namespace,...>` adds one generated tool per method of those namespaces to the default tools (a namespace is intersected with the never-offered list; an unknown one lists nothing); `--tools all` lists one generated tool per allowed method and not the five fixed tools (the behaviour before ADR-0196); the task tools are listed in every mode (ADR-0268). Their schemas come from one `api.describe` selection per 64 namespaces, not per method. Without `--tools`, no schema is fetched until `api_schema` asks.
- **Task tools** (fixed, written by hand, each built only from API requests the session could send itself):
  - `studio_summary`: canvases, scenes with their items, sources, current profile and collection, recording and stream state, in one compact JSON value (the answers of `studio.get`, `scene.list`, `source.list`, `profile.list`, `collection.list`, `record.status` and `stream.status` the scopes allow; a refused one shows its error kind). The stream state's `available` (control API 1.93, ADR-0148) tells an agent that streaming is off, so it does not try Go live. In the hint state it answers the hint.
  - `scene_build {canvas?, scene, sources: [{type, name?, settings?, layout?, ...}]}` (built with control API 1.164): creates or fills a scene through one `edit.apply`, so it is one undo step named after the scene. `scene` is a name: the scene of that name in `scene.list` is filled, else a new scene is added. Each source is one `source.add` into that scene (`type` is a type id such as `org.rbs.source.text`, or a short kind such as `text`; `name` is its name; every other key, such as `text`, `path`, `url`, `adapter`, `target`, `stamp` or `with_audio`, is passed to `source.add` as it is), then `source.set_settings {settings}` when `settings` is given, then `item.set_box` with `layout {position: [x, y], size: [w, h]}` on `canvas` (`main`, the default, or `vertical`) when `layout` is given, then `item.set_style` with `style` (as `item.set_style`'s, so a text's background is set here, ADR-0274) on the item `source.add` answered, on the same canvas, when `style` is given (control API 1.171). A list that would need more than `edit.apply`'s 64 operations is a tool error before anything is sent. Answers `{scene, sources}`: the scene id and the new source ids, in order. A refused operation leaves the collection unchanged and the tool error names the operation (`data.operation`, the index in the `edit.apply` list). Listed only when the server lists `edit.apply` and `scene.list` for the session.
  Each task tool names the protocol minor it needs and is not listed for an older server. More task tools are added only with a spec change.
- **Errors.** An API error becomes a tool error (`isError: true`) with its kind (`scope_denied`, `not_permitted`, `conflict`, `invalid_params`, ...) and message, so the agent can correct itself. After a successful start, protocol failures (lost connection, a failed reconnection handshake) are tool errors, never a crash of `rbs-mcp`.

### Prompts and resources

Not built yet; the server `instructions` are.

- Server `instructions`: a short text (what RBS is, read `studio_summary` first, edits are undoable and live actions are not).
- Prompts: one per documented workflow (for example "set up a vertical canvas", "prepare a recording"), from Markdown files compiled into `rbs-mcp`.
- Resources: `rbs://guide/<topic>` (the same Markdown files) and `rbs://schema` (the connected RBS's JSON Schema).
- Prompt, resource and instruction text comes only from the build. Text from RBS state is never placed in it.

### Never

- Never logs, returns or stores the token, stream keys or the stream server address (the API does not return the last two at all).
- Never offers `tokens.*` or plugin methods, whatever the token's scopes.
- Never reaches RBS other than through the control API.

## Errors and failure behaviour

Each tool call is independent: a failed call leaves the session usable. An edit refused by the API changed nothing (`edit.apply` is all or none).

## Performance requirements

None inside RBS: `rbs-mcp` is a separate process, and RBS serves it as any API client, under the same rate limits. `rbs-mcp` reads the `api.describe` index once per connection, and schemas only for what an agent asks about (or `--tools` lists).

## Conformance tests

- Against a fake `ControlTarget` over real IPC: tools listed match the scopes and permissions of the token (View only lists only `read` tools); a `control` token never sees `admin` tools; a token without the irreversible-actions permission sees no `live` or `destructive` tools; `tokens.*`, `edit.undo` and `edit.redo` are never listed, also with a token that holds `tokens`.
- Against a server one protocol minor older (no narrowing), `rbs-mcp` exits non-zero and lists no tool.
- Server side, bypassing `rbs-mcp`, against the real `rbs-app` target: a View only token gets `scope_denied` for a `control` method; a token without the permission gets `not_permitted` for `record.start`, for an edit of a source in a nested scene of the program while recording, and for `edit.undo` of an on-air step, and each refusal is audited. The on-air function itself is tested directly in `rbs-scene`.
- `profile.import` of a file with a stream server leaves the imported profile without one; `profile.export` writes no server; an export to an existing path gets `file_exists` and leaves the file unchanged.
- `session.authenticate` after another request on a same-user IPC session is refused; a request pipelined by `rbs-mcp` before the answer does not exist (the client test checks it sends nothing).
- Without the permission: `canvas.set` and `settings.set {canvas}` on a recording canvas, a volume change of a source in its mix, adding a network source, an image source with a UNC path or an `http://` URL, a UNC recording folder, a plugin or unknown source type with opaque settings, and `tokens.create` asking for the permission get `not_permitted`; an `edit.apply` with one such operation is refused as a whole and changes nothing.
- `profile.import` of a file that is not a profile returns kind, line and column, and no text of the file.
- A tool name for every built-in method matches MCP's name pattern, and no two methods map to the same name.
- A newer server's duplicate, invalid, colliding or reserved tool name refuses the catalog; unknown scopes and `plugins` or `tokens` scopes never make tools, while unknown effects require irreversible permission.
- A missing or unknown effect gives `destructiveHint: true`.
- An edit made through `rbs-mcp` is undone by the app's own undo.
- Without a token, `rbs-mcp` exits non-zero; the token never appears in stdout, stderr or any tool result (searched for in all output of the test run).
- Names, input schemas and annotations of generated tools match a snapshot of the schema; a server-advertised method absent from the client build is still listed and routed to that server.
- `scene_build` makes exactly one undo step; a refused operation in its list leaves the collection unchanged.
- A source name and a window title containing instructions are returned as values and appear in no tool description, input schema, prompt or instruction (`tools/list` and `prompts/list` searched).

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **MCP** (from the status page, 2026-12-04): Settings › AI tools is on (ADR-0134): Start serves IPC for the AI tools token (with remote control off: no port, token-only IPC), Stop closes its sessions and removes the endpoint, Start when RBS opens, access and the irreversible-actions permission, New token (`agent-token` rotated, `rbs-mcp` reconnects by itself), the connection line for Claude Desktop, Claude Code, Cursor, VS Code and Other (a whole JSON file for the first three), the picked tool's own configuration file with Show in folder (RBS never writes it), a note with the build command when a Cargo build has no `rbs-mcp` beside `rbs`, connected AI tools by their reported names, and the last 20 actions. `rbs-mcp` connects over IPC with the token from `--token-file`, takes its method list from the server's `api.describe` (the server builds that list from `rbs-api::request::METHODS`), lists one tool per method the token allows and `studio_summary`, and waits in a hint state with spaced retries. All 192 built-in methods have type-derived input and result schemas served by `api.describe`; older servers without schemas fall back to parameter names from the control API spec without type information. MCP publishes output schemas whose root is an object. Descriptions come from the spec. `scene_build` builds a scene as one undo step through `edit.apply` (protocol 1.164). Not built: prompts and resources, `rbs-cli token create --agent` writing `agent-token`, and packaging `rbs-mcp` beside `rbs` (no installer yet)

## Open questions

- MCP over HTTP and remote RBS (WebSocket with a pinned key): own reviews.
- Mapping event subscriptions to MCP resource updates.
