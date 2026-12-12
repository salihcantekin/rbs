# Known issues

Problems in the current release that are known and not fixed yet, and what to do about them. For everything RBS does and does not do yet, see [status](status.md).

## Before you report a bug

1. In RBS, open Settings › Advanced, set **Log detail** to Detailed, do what went wrong again, then press **Save logs**. It makes a zip of the last runs' logs with stream keys, passwords and your home folder taken out. Look it over before you attach it.
2. Search the [open issues](https://github.com/salihcantekin/rbs/issues) first, then use the bug form.

Where the logs are, if RBS does not start:

| System | Logs | Settings and scene collections |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\RBS\logs` | `%APPDATA%\RBS` |
| macOS | `~/Library/Logs/RBS` | `~/Library/Application Support/RBS` |

Crash reports are in the `crash-reports` folder inside the settings folder.

## First start

- **Windows SmartScreen** says the publisher is unknown, because downloads are not code-signed yet. Choose **More info**, then **Run anyway**.
- **macOS** says it cannot check RBS for malicious software. On macOS 14 and earlier, right-click RBS.app and choose **Open**. On macOS 15 and later, try to open it once, then go to System Settings › Privacy & Security and press **Open Anyway** next to RBS.
- **macOS permissions**: the first screen, window or camera source asks for Screen Recording or Camera permission. Grant it in System Settings › Privacy & Security; RBS reopens the source when you do.

## Current limitations

| Area | Issue | Workaround |
| --- | --- | --- |
| Remote guests | Not in download builds yet ([ADR-0245](adr/0245-download-builds-compile-the-guest-feature-off.md)). | None for now. |
| Browser source | Needs its engine (about 200 MB) downloaded once in Settings › Add-ons. | Download it there. |
| Background removal on Windows | ONNX Runtime and the model files are placed by hand ([ADR-0179](adr/0179-camera-background-removal.md)). | See [person mask port](specs/person-mask-port.md) for the file names and folder. |
| NDI | Needs the NDI Runtime from ndi.video; NDI sources stay hidden in Add source until it is installed. Receive only, no NDI output yet. | Install the NDI Runtime, then restart RBS. |
| Virtual camera on Windows | Not in the download; it needs a signed installation. | Use a projector window or window capture in the other app. |
| macOS on Intel | Built but not tested on Intel hardware. | Please report what you find. |
| Updates | RBS does not check for new versions. | Watch the repository's releases (Watch › Custom › Releases). |
| Linux | No download; building from source is incomplete. | None for now. |
