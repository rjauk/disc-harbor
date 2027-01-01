<p align="center"><img src="docs/icon.png" width="96" alt="Disc Harbor icon"></p>

<h1 align="center">Disc Harbor</h1>

<p align="center"><b>A modern music manager for MiniDisc recorders</b><br>
Send your music to Net MD recorders, name discs from MusicBrainz, print labels, rip CDs, record records and tapes, and tidy your music library.<br>
Windows · Linux · macOS</p>

<p align="center">
  <a href="https://github.com/rjauk/disc-harbor/releases/latest"><b>⬇ Download the latest release</b></a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="https://github.com/rjauk/disc-harbor/wiki"><b>📖 User guide</b></a> ·
  <a href="#reporting-bugs-and-asking-for-features">Report a bug or ask for a feature</a> ·
  <a href="https://buymeacoffee.com/rjauk">☕ Buy me a coffee</a>
</p>

> [!WARNING]
> **Disc Harbor is beta software.** It works for its author, but it hasn't been tested on many recorders or computers, and it will have bugs. It can write to your Minidiscs and can change your music files' tags and folders (the library clean-up asks first and can be undone), so **keep a backup of music you care about**.
>
> **It's free, and it comes with no support and no warranty.** You're welcome to use it, share it and change it (see [Licence](#licence)), and to [report problems or suggest ideas](#reporting-bugs-and-asking-for-features), but there's no promise of an answer, a fix or a new feature.

![Disc Harbor: My Music on the left, the recorder's disc on the right](docs/screenshots/main.png)

Frosted-glass panels over a softly lit background, with its own hand-drawn icons on every button and dialog: Disc Harbor is meant to be pleasant to look at as well as easy to use.

## Download

Get the file for your computer from the **[latest release](https://github.com/rjauk/disc-harbor/releases/latest)**:

| Computer | File | |
|---|---|---|
| Windows 10 or 11 | `DiscHarbor-<version>-windows-x64.zip` | Everything works, LP2/LP4 encoder included |
| Linux, 64-bit (Ubuntu 22.04 or newer, and similar) | `disc-harbor-<version>-linux-x86_64.tar.gz` | LP2/LP4 encoder included, Hi-MD writing new |
| Mac, macOS 11 or newer (Apple silicon or Intel) | `DiscHarbor-<version>-macos.dmg` | LP2/LP4 encoder included (from 0.1.13) |

`SHA256SUMS.txt` on the same page lets you check a download arrived intact.

## What it does

- **Send music to a MiniDisc** over USB (Net MD), in SP, LP2 or LP4, from MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis and WAV (and ATRAC files as they are). Rename, move, group and delete tracks, and name the disc. **Gapless albums** (off unless you switch it on) lets live albums, DJ mixes and classical play straight through, with no gap or click.
- **Name a disc from its album.** Got a disc of untitled tracks? Type the album, and Disc Harbor finds it on MusicBrainz, compares the editions with the disc's track lengths, picks the best fit (even when a song was split in two or tracks are missing), and lets you check the names before writing them.
- **Label maker**: print a J-card for the case (cover, spine and track list, in four common styles) and stick-on labels for the disc itself (a main label with matching shutter and recess labels), all filled in from the disc (or from any album in My Music: right-click its name), with the cover found for you. Covers can fill the front or label whole, with nothing cut off. Every part can be changed; labels for several discs share an A4 or Letter page, printed or saved as a PDF.
- **My Music**: browse your music by artist, album, cover art or as one list. Play it first, then drag it onto the disc. Music can live on a NAS: **Add network folder** takes its address (`smb://nas/music` or `\\nas\music`, with a user name and password if the share needs them) on Windows and Linux, and connects again after a restart.
- **Rip CDs** to FLAC or WAV, named from MusicBrainz, with covers (Windows, Linux and Mac).
- **Record records and tapes** from a line-in or USB deck (or everything the computer plays; on Windows also one app's sound), cut into tracks at the gaps (or to the album's track lengths), and named, even by their sound (AcoustID). On Linux each input and connector (Line In, Microphone) is listed as the desktop's sound settings show it, with its input volume beside the level meter.
- **Clean up your library**: fix garbled text and messy names, find albums and covers, merge duplicate artists, sort files into Artist \ Album folders, and tidy empty folders. Nothing changes until you press Apply, and everything can be undone. Duplicate copies, leftovers and tracks you delete aren't deleted straight away: they go to **Disc Harbor's Recycle Bin** (a `_Set aside by Disc Harbor` folder in your music folder, as network drives have no Recycle Bin of their own), and **Empty Recycle Bin** deletes them for good once you're sure.
- **Edit tags**, one track or a whole album, with quick fixes for titles copied from file names, and mark compilations.
- **Hi-MD discs** (Hi-MD recorders in Hi-MD mode): see what's on them, and write PCM, ATRAC3plus, LP2 and LP4 tracks to them (and MP3 files as they are), rename, move, group, delete and erase, and copy tracks back to the computer (Save to PC). This is done by Disc Harbor's Hi-MD writer, a small separate program included in every download (see [LICENSES.md](LICENSES.md)). Hi-MD writing is new, so try it first with a disc whose music you have elsewhere. Only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3; older ones like the MZ-NH700 list the tracks but can't play them.
- **Updates**: Disc Harbor tells you when a new version is out. **Update now** downloads it (Windows, Linux, and Mac from 0.1.13), checks it arrived intact and restarts into it, keeping your music and settings. It waits while music is being sent, recorded or ripped.

| | |
|---|---|
| ![Naming a disc from an album found on MusicBrainz](docs/screenshots/namer.png) | ![Clean up library: suggestions to tidy names, albums, covers and folders](docs/screenshots/cleanup.png) |
| **Name from album**: the disc's tracks matched to the album by their lengths | **Clean up library**: tick the fixes you want, then Apply |
| ![Ripping a CD named from MusicBrainz](docs/screenshots/rip.png) | ![Recording a record from the line-in, cut into tracks](docs/screenshots/record.png) |
| **Rip a CD** to FLAC, named from MusicBrainz | **Line in**: record a record or tape and cut it into tracks |
| ![Settings, each group in its own card with an icon](docs/screenshots/settings.png) | ![Help, with the setup steps and tips](docs/screenshots/help.png) |
| **Settings** in four tabs, each group in its own card | **Help**: getting started, what it can do, Hi-MD discs and support |

![Browsing My Music by cover art](docs/screenshots/covers.png)

## Getting started

### 1. Install it

- **Windows**: unzip the download and double-click **Disc Harbor.exe**. Windows may say *"Windows protected your PC"* because the program isn't signed by a known publisher: click **More info**, then **Run anyway**. Then click **Install on this computer** (top right) to add it to the Start menu, or just keep running it from the folder.
- **Mac**: open the `.dmg` and drag **Disc Harbor** to **Applications**. The first time, right-click (or Control-click) it in Applications and choose **Open**, then **Open** again; on newer macOS you may need **System Settings › Privacy & Security › Open Anyway**.
- **Linux**: unpack the download (`tar -xzf disc-harbor-*.tar.gz`) and run **`./install.sh`** in the new folder. It installs Disc Harbor for you, adds it to the applications menu and offers to add the USB permission rule recorders need (it asks for your password once).

Each download has a **Read me** with more detail, and the **[user guide](https://github.com/rjauk/disc-harbor/wiki)** on the wiki explains every feature step by step.

### 2. Add your music

Open **My Music › Add › Files and Folders** and add the folder(s) your music is in. Disc Harbor reads the tags and remembers your library; press **Rescan** after adding new music. Until then it shows a few sample tracks so you can look around.

### 3. Connect your recorder

Plug in your MiniDisc recorder with its USB cable, switch it on and put a disc in. It appears on the right.

- **Windows**: the first time, Disc Harbor offers **Set up USB driver**. It attaches the *WinUSB* driver that comes with Windows: choose **Yes** when Windows asks. This is needed once per computer, and no Sony software or drivers are needed.
- **Mac**: nothing to set up.
- **Linux**: the permission rule from `install.sh` does it.

No recorder to hand? Press **Try demo disc** to try everything with a pretend one.

### 4. Send music

Select tracks (or a whole album) on the left, choose **SP** (best quality), **LP2** (2× the music) or **LP4** (4×) in the middle, and press **Send** or drag them onto the disc. The bar under the disc shows how much will fit. Rename tracks and the disc with **Rename**, or use **Name from album...** for discs recorded without titles.

> LP2 and LP4 need the free *atracdenc* encoder. It comes with the Windows, Linux and Mac versions.

### Recorders

Disc Harbor talks to Net MD recorders over USB, including Sony's MZ-N and MZ-NH Walkmans (MZ-N510, N710, N910, N10, NH600, NH700, NH900, NH1 and others), MZ-RH710/910/10 and MZ-RH1, Net MD decks and hi-fi systems (MDS-JB980, MDS-S500, CMT ranges), and models from Aiwa, Sharp, Panasonic and Kenwood. Copying tracks back from a Net MD disc to the computer works with the MZ-RH1 only (a limit of the recorders themselves); from a Hi-MD disc it works with any Hi-MD recorder. Hi-MD Walkmans work in Net MD mode; in Hi-MD mode their discs show up as a drive, and Disc Harbor can view them and write to them. Windows asks for permission (admin) once per batch written to a Hi-MD disc (not for "MP3 as is"); Linux asks for your password when it has opened the disc read-only. On a Mac, Hi-MD discs take "MP3 as is" only for now (macOS doesn't let programs send the recorder's signing commands); an experiment switch in Settings tries the rest on newer macOS versions.

## Privacy

Disc Harbor has no accounts, adverts or tracking. It only goes online to look things up when you use a feature that needs it:

- **MusicBrainz** (musicbrainz.org) for album, artist and track names: it's sent the album or artist you search for, or a CD's track layout.
- **Cover Art Archive** (coverartarchive.org) for album covers.
- **AcoustID** (api.acoustid.org) to name recordings by their sound, only if you enter your own free AcoustID key: it's sent a fingerprint of the recorded sound.
- **GitHub** (api.github.com), once a day at most, to see if a new version of Disc Harbor is out. Nothing about you or your music is sent. You can turn this off in **Settings › Updates**. When you press **Update now**, the new version is downloaded from GitHub.

Your settings and the saved list of your music stay on your computer.

## Reporting bugs and asking for features

Found a bug or have an idea? Open an issue on GitHub. You need a free GitHub account.

1. Check the **[existing issues](https://github.com/rjauk/disc-harbor/issues)** first: if someone has reported it already, add a 👍 or a comment to theirs.
2. Otherwise choose **[New issue](https://github.com/rjauk/disc-harbor/issues/new/choose)** and pick:
   - **Something isn't working**, for bugs. Say what you did, what you expected and what happened, your computer and recorder, and paste the **Log** (the panel at the bottom of the window has a **Copy** button). If something hung or failed, attach the activity log too (**Help › Problems and support › Open the activity log**). Screenshots help.
   - **An idea or feature request**, for anything Disc Harbor could do or do better.

Please don't include private details (e-mail addresses, keys). As above, Disc Harbor comes with no support, so there's no promise of a reply, but every report is read.

## Building it yourself

You need [Rust](https://rustup.rs) (stable).

```sh
git clone https://github.com/rjauk/disc-harbor.git
cd disc-harbor
cargo build --release
target/release/disc-harbor
```

- **Linux** also needs a C compiler, `pkg-config` and the ALSA headers (Debian/Ubuntu: `sudo apt install build-essential pkg-config libasound2-dev`).
- **Windows**: the program's icon is added when building with the GNU toolchain (`stable-x86_64-pc-windows-gnu`).
- `cargo build` makes two programs: `disc-harbor` and its Hi-MD writer `disc-harbor-himd` (from [`himd-writer/`](himd-writer), GPL-2.0-only, [why](LICENSES.md)). Keep them in the same folder.
- `cargo test` runs the tests. The scripts in [`packaging/`](packaging) make the downloads (see [DISTRIBUTING.md](packaging/DISTRIBUTING.md)), and GitHub Actions builds the Windows, Linux and Mac versions on every change.
- Want to change something? Fork the project and send a pull request: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Disc Harbor is free software under the **GNU General Public License, version 3 or later** ([LICENSE](LICENSE)). It comes with **no warranty**.

It's built with many open-source libraries, each under its own licence. They're listed, with their licence texts, in [licenses/THIRD-PARTY-LICENSES.txt](licenses/THIRD-PARTY-LICENSES.txt), included in every download. The Windows and Linux versions carry the [atracdenc](https://github.com/dcherednik/atracdenc) encoder (LGPL-2.1); its source is attached to every release. Hi-MD support builds on [himd-js](https://github.com/asivery/himd-js) and the linux-minidisc project; the Hi-MD writer that's ported from himd-js is a separate program in every download, `disc-harbor-himd`, under GPL-2.0-only ([`himd-writer/`](himd-writer)), and Net MD on the [minidisc](https://github.com/G2-Games/minidisc-rs) library, both of which build on [netmd-js](https://github.com/cybercase/netmd-js) and Web MiniDisc. See [LICENSES.md](LICENSES.md) for the details.

MiniDisc, Net MD, Hi-MD, ATRAC and Walkman are trademarks of Sony. Disc Harbor is an independent project and is not made or endorsed by Sony. Album details come from [MusicBrainz](https://musicbrainz.org) and covers from the [Cover Art Archive](https://coverartarchive.org).

## Support the project

Disc Harbor is made in spare time and is free for everyone. If you like what I do and it's brought your MiniDiscs back to life, please consider **[buying me a coffee](https://buymeacoffee.com/rjauk)** ☕. It's entirely optional, but it's very much appreciated.

<p align="center"><a href="https://buymeacoffee.com/rjauk"><b>☕ Buy me a coffee</b></a></p>
