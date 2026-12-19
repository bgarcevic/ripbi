### Downloads

For the **CLI**, choose the `ripbi-<version>-<target>` archive for your
platform. It contains both command names, `ripbi` and `rib`.

For the **desktop app** (experimental), choose the archive whose name starts
with `ripbi-desktop-`, then extract it.

| Platform | What to open |
| --- | --- |
| Windows x64 | Run `ripbi-desktop.exe` from the ZIP. The executable is unsigned, so SmartScreen may show an unknown-publisher warning. |
| macOS on Apple silicon | Open `ripbi.app` from the ZIP. The app is unnotarized. For the first launch, you may need to right-click and choose **Open**, or allow it in **System Settings → Privacy & Security**. |
| Linux x64 | Run `ripbi-desktop` from the tarball. For a launcher entry, use the included `ripbi.desktop` and `ripbi.png`. |

Use `sha256sums.txt` to verify any archive. For CLI upgrades, use
your package manager or run `ripbi update` for script installs. The desktop app downloads and verifies its own
update, then offers **Restart to update**.
