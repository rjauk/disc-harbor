> **Beta software, free to use, with no support and no warranty.** Keep a backup of music you care about. Problems and ideas: [open an issue](https://github.com/rjauk/disc-harbor/issues/new/choose). See the [README](https://github.com/rjauk/disc-harbor#readme) for getting started.

## What's new in 0.1.2

- **Update notices.** Disc Harbor looks on GitHub once a day for a newer version. When there is one, a small "Update available" link appears at the top right, opening the download page. Only the app's name and version are sent. You can turn it off, or check by hand, in **Settings › Updates**.
- **Long names fit their columns.** In My Music and the disc lists, long track, artist and album names end with "…" instead of running into the next column. Hover over one to see it in full.
- **Tidier times.** Very long totals, such as a big Compilations entry, show as hours (for example "265 h"), with the full length on hover.
- **Settings scrolls**, so its last sections can always be reached. The "Buy me a coffee" link moved from the top bar into Settings and Help.

## What was new in 0.1.1

- **Hi-MD writing is included.** Writing to Hi-MD discs (PCM, ATRAC3plus, LP2, LP4) now works in the downloads on Windows. It's done by Disc Harbor's Hi-MD writer, a small separate program shipped next to the app with its own licence (GPL-2.0-only).
- **Disconnect for Hi-MD recorders.** A Disconnect button on the recorder's tab ends the session like "Safely remove" in Windows, so the recorder stops spinning its disc.
- **Fewer "Finishing the disc failed" errors.** When the recorder is still busy saving music at the end of a Hi-MD write, Disc Harbor now waits and asks again instead of giving up. If a disc is ever left unconfirmed, a **Finish the disc** button appears to fix it.
- **Quieter with Hi-MD drives.** Disc Harbor no longer reads a plugged-in Hi-MD disc every few seconds.
- **Help** has a "Report a bug or ask for a feature" button, and there's a quiet "Buy me a coffee" link next to it.
- The Hi-MD notes are folded into one line, "Your recorder is in Hi-MD mode: what that means".

## Downloads

| Computer | File | How to install |
|---|---|---|
| Windows 10 / 11 | `DiscHarbor-…-windows-x64.zip` | Unzip, double-click **Disc Harbor.exe**, then **Install on this computer** (top right). |
| Mac (macOS 11 or newer, Apple silicon or Intel) | `DiscHarbor-…-macos.dmg` | Open it, drag **Disc Harbor** to Applications, then right-click it › **Open** the first time. |
| Linux (x86_64) | `disc-harbor-…-linux-x86_64.tar.gz` | Unpack it and run **./install.sh** in the folder. |

Each download has a **Read me** with the details. `SHA256SUMS.txt` lets you check a download arrived intact.

LP2/LP4 is built in on Windows; on a Mac or Linux it needs the free atracdenc encoder installed (see the Read me). SP works everywhere. Hi-MD discs can be viewed everywhere and written to on Windows, by Disc Harbor's Hi-MD writer (`disc-harbor-himd`), a small separate program in every download with its own licence, GPL-2.0-only (see [LICENSES.md](https://github.com/rjauk/disc-harbor/blob/main/LICENSES.md)). Hi-MD writing is new: try it first with a disc whose music you have elsewhere.

`atracdenc-0.2.3-source.tar.xz` is the source code of the atracdenc encoder carried in the Windows download (LGPL-2.1).
