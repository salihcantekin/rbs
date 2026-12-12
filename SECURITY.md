# Security policy

## Supported versions

RBS is in beta. Only the latest release receives security fixes.

| Version | Supported |
| --- | --- |
| Latest 0.x release | Yes |
| Older releases | No |

## Reporting a vulnerability

Please do **not** open a public issue, discussion or pull request for a security problem.

Report it privately through GitHub: on the repository's **Security** tab, choose **Report a vulnerability** ([direct link](https://github.com/salihcantekin/rbs/security/advisories/new)). Include:

- what an attacker can do, and what they need first (local access, the same network, a crafted file or page),
- the RBS version and system,
- steps to reproduce, or a proof of concept.

You get a first answer within 7 days. Once a fix is released, the advisory is published with credit to you unless you prefer otherwise.

## Scope

Areas that handle outside input and matter most:

- the control API (WebSocket, tokens, TLS) and the MCP server for AI tools,
- importers of outside files (OBS scene collections, media files, fonts, images),
- the browser source helper process (it renders web pages),
- downloads of add-ons (checksums, archive extraction),
- stream keys and tokens kept in the system keychain.

Download builds are not code-signed yet. Only download RBS from this repository's [Releases](https://github.com/salihcantekin/rbs/releases) page and check the `.sha256` file next to each zip.
