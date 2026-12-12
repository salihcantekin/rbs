# ADR-0235: Keep access tokens in the credential store so they can be copied again

- Status: Accepted
- Date: 2026-12-09
- Deciders: Salih (owner), independent AI review

## Context

[ADR-0044](0044-control-api-protocol-and-security.md) decision 9 stores only `SHA-256(token)` and shows a token once. The owner wants a copy button on each token row in Settings > Remote control, so an app can be set up again later without making a new token. With only a hash on disk this is impossible.

The stream key already lives in the operating system's credential store (the macOS Keychain, the Windows Credential Manager) behind the `KeyStore` trait, written on save and read only on use ([stream key](../../crates/rbs-studio-host/src/stream_key.rs), ADR-0159 decision 2). The same mechanism fits here.

## Decision

This ADR **amends decision 9 of ADR-0044** in one point: a token made in the Settings window is no longer "shown once only"; the app can show it again. Everything else in decision 9 stays: the server stores and compares only `SHA-256(token)`, and a stolen settings file reveals no token. ADR-0044 gets a `## Review` pointer to this ADR when it is Accepted.

1. **Where the copy lives.** The app keeps a readable copy in the credential store through the `KeyStore` trait (as the stream key does): service from `system_for` and the copy's own service name (ADR-0230 `for_copy`, never a shared `RBS`), account `access-token/<first 16 hex digits of the token's hash>`. The hash is stable and never reused, so a reused or renamed token name cannot hit another token's entry. `remote-control.toml` is not told about it.
2. **Where the code lives.** A small token-entry helper in `rbs-app`, next to the Settings token code. `rbs-api`, `rbs-remote-settings` (used by `rbs-cli`) and the studio host gain no store dependency.
3. **Create order.** Write the store entry first, then save the hash to the file. If the store write fails, the token is still made and shown once, and its row has no copy button (the status line says why). If the file save fails after the store write, delete the entry.
4. **Copy on click only.** The button reads the entry when pressed, hands it to the page, which puts it on the clipboard (only Slint reaches it) and clears it again. Nothing reads the store at start-up, when the page opens or on a timer (P13). The read is one local entry made by this same app, so the OS asks nothing; it runs on the window thread, not a worker (the review asked for a worker; a worker would need a second route into the window for one cheap read, so this stays synchronous and is noted here). The token is never logged, never in a setting, URL or API answer.
5. **Which rows get the button.** Every user token (not the AI tools token), only where the store is persistent (macOS Keychain, Windows Credential Manager). A row cannot tell cheaply whether an entry exists, so a token made by `rbs-cli` or before this change also shows the button, and pressing it says "cannot be copied: make a new token for the app". Where only the memory store exists (Linux today) there is no button at all.
6. **Revoke and Undo.** Revoke deletes the entry at once and keeps the token text in memory for the undo window; Undo writes it back (and re-adds the hash as today). If the app closes during the window, the token is revoked and its entry is gone. If the restore write fails, the token returns without a button and the status line says so. No timer and no listing of the store are needed. Tokens cannot be renamed.

## Consequences

- Whoever can unlock the user's credential store, or run as the same user, can read these tokens. A same-user program could already connect over IPC with every scope (ADR-0044 decision 10), so this adds no new power, but it is now a second route; the ADR says so on purpose.
- A token copied again is the same token; revoking still cuts off every app using it.
- `rbs-cli` tokens keep show-once.
- Tests (all on the memory store, no OS store): button only with an entry; one read per click; create with store failure; create with file-save failure removes the entry; revoke with and without Undo; Undo after a failed restore; reused name after revoke keeps the new entry; second copy uses its own service; token text never in logs or the file.
- Docs: remote control text says "shown once" only for CLI tokens.
- A visible change: one ghost copy-icon button per eligible row beside Revoke. It needs the owner's dark-theme screenshot approval (CLAUDE.md rule 16).

## Alternatives considered

- **Store the token in `remote-control.toml`.** Anyone who can read the file gets every token; gives up decision 9. Rejected.
- **Encrypt the token in the settings file.** The key would have to live somewhere; the credential store is that place already.
- **No copy, add "Regenerate".** Safe, but every app using the token must be reconfigured. Not what the owner asked for.
- **Ask for the user's presence on every copy** (Touch ID, Windows Hello). Adds platform code; the OS credential store already protects the entry. Can be added later behind the same button.

## Review

1. Independent AI session (fresh, given the ADR and code), 2026-12-09: changes requested, 11 concerns. Resolved in the text: the account is keyed by the token hash (name reuse), revoke deletes at once and Undo writes back from memory (no timer, no store listing), the helper lives in `rbs-app`, creation order and failure cases, the copy's own keychain service (ADR-0230), no button on a memory-only store, the same-user risk stated, a presence-gated read added as an alternative. Not taken: the worker-thread read (decision 4 says why).
2. Owner approval, Salih, 2026-12-09 (decision card in the project thread, and the screenshot of the button).
