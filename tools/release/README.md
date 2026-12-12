# Releases

Download zips are made by the **Release** workflow ([.github/workflows/release.yml](../../.github/workflows/release.yml)), started by hand by a maintainer. It never publishes by itself: it leaves a draft release to check and publish.

## Making a release

1. On `main`: set the version in the workspace `Cargo.toml` (and `crates/rbs-browser-cef/Cargo.toml`), run `cargo update -w`, and move the `## [Unreleased]` entries of [CHANGELOG.md](../../CHANGELOG.md) under `## [<version>] - <date>`. Merge that.
2. Actions › Release › Run workflow. Inputs: the version without `v` (for example `0.1.0-beta.2`), the ref to build (default `main`), pre-release yes or no, and whether to build macOS Intel.
3. The workflow checks the version against `Cargo.toml` and the changelog, runs the guest switch test, makes `THIRD_PARTY_LICENSES.txt`, builds Windows x64, macOS arm64 and macOS x64 with [tools/package](../package/README.md) (always without the guest feature, ADR-0245), and creates a draft release `v<version>` with the zips, their `.sha256` files, the licence file and the changelog section as notes.
4. Open the draft on the Releases page, read it, and press **Publish**.

## Files here

| File | Use |
| --- | --- |
| `about.toml` | [cargo-about](https://github.com/EmbarkStudios/cargo-about) configuration; its accepted list mirrors `deny.toml`. |
| `third-party-licenses.hbs` | Template of `THIRD_PARTY_LICENSES.txt`. |
| `third-party-extra.txt` | Notices for components that are not compiled in (CEF, NDI Runtime, FFmpeg, ONNX Runtime), appended to the file. |

Make the licence file locally with:

```sh
cargo about generate --workspace --fail -c tools/release/about.toml \
  tools/release/third-party-licenses.hbs > THIRD_PARTY_LICENSES.txt
cat tools/release/third-party-extra.txt >> THIRD_PARTY_LICENSES.txt
```

## Signing

Downloads are not code-signed with a paid certificate. On macOS, `RBS.app` is signed with a self-signed identity "RBS Release" (never ad hoc, see `crates/rbs-app/macos/sign-lib.sh`). Store one such identity as the repository secrets `MACOS_SIGN_P12` (base64 of the `.p12`) and `MACOS_SIGN_P12_PASSWORD`, so every release carries the same certificate and macOS keeps users' camera and screen permissions across updates. Without the secrets, each run makes a new certificate.

Make the identity once on a Mac:

```sh
cat > cert.cnf <<'CNF'
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = RBS Release
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config cert.cnf -keyout key.pem -out cert.pem
/usr/bin/openssl pkcs12 -export -inkey key.pem -in cert.pem -name "RBS Release" -out rbs-release.p12
base64 -i rbs-release.p12 | pbcopy   # paste as MACOS_SIGN_P12
rm key.pem cert.cnf                  # keep rbs-release.p12 somewhere safe and private
```
