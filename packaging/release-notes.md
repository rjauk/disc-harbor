> **Beta software, free to use, with no support and no warranty.** Keep a backup of music you care about. Problems and ideas: [open an issue](https://github.com/rjauk/disc-harbor/issues/new/choose). See the [README](https://github.com/rjauk/disc-harbor#readme) for getting started.

## What's new in 0.1.4

**Windows and Linux only this time.** The Mac version is temporarily removed from new releases because GitHub's build service kept having no Mac free to build on. The last Mac download is in [0.1.2](https://github.com/rjauk/disc-harbor/releases/tag/v0.1.2). (0.1.3 was never published for the same reason; everything planned for it is here.)

- **Gapless albums.** Tracks that follow on in an album (live albums, DJ mixes, classical) can now play straight through with no gap or click. Turn on **Gapless albums** under the record mode; it's off unless you switch it on. It works in SP, LP2 and LP4 on Net MD, and in the ATRAC formats on Hi-MD.
- **MP3 as is on Hi-MD.** MP3 files can go onto a Hi-MD disc exactly as they are, with no conversion, so nothing is lost. Windows doesn't ask for an administrator. Only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3; older ones like the MZ-NH700 list the tracks but can't play them.
- **Linux fixes.** **Add folder** and **Add files** no longer crash on Linux. Net MD recording works from Linux too.
- **Crash notes.** If Disc Harbor ever crashes, it writes what happened to `crash.log` in its settings folder, so it can be attached to a bug report.

Known issue: on Linux, the Hi-MD disc is usually opened read-only, so "MP3 as is" can't write to it there yet. Disc Harbor now says so plainly. Hi-MD writing on Linux is the next thing being worked on.

## What was new in 0.1.2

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
| Linux (x86_64) | `disc-harbor-…-linux-x86_64.tar.gz` | Unpack it and run **./install.sh** in the folder. |

Each download has a **Read me** with the details. `SHA256SUMS.txt` lets you check a download arrived intact.

LP2/LP4 is built in on Windows; on Linux it needs the free atracdenc encoder installed (see the Read me). SP works everywhere. Hi-MD discs can be viewed everywhere and written to on Windows (MP3 as is also needs no Windows, but Linux usually opens the disc read-only for now), by Disc Harbor's Hi-MD writer (`disc-harbor-himd`), a small separate program in every download with its own licence, GPL-2.0-only (see [LICENSES.md](https://github.com/rjauk/disc-harbor/blob/main/LICENSES.md)). Hi-MD writing is new: try it first with a disc whose music you have elsewhere.

`atracdenc-0.2.3-source.tar.xz` is the source code of the atracdenc encoder carried in the Windows and Linux downloads (LGPL-2.1).
