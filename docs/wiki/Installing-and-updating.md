# Installing and updating

Download the file for your computer from the [latest release](https://github.com/rjauk/disc-harbor/releases/latest).

| Computer | File |
|---|---|
| Windows 10 or 11 | `DiscHarbor-<version>-windows-x64.zip` |
| Linux, 64-bit (Ubuntu 22.04 or newer, Linux Mint and similar) | `disc-harbor-<version>-linux-x86_64.tar.gz` |
| Mac, macOS 11 or newer (Apple silicon or Intel) | `DiscHarbor-<version>-macos.dmg` |

`SHA256SUMS.txt` on the same page lets you check a download arrived intact.

The Mac download is sometimes added to a release a few hours after the others (GitHub's Macs, which build it, are often busy). If a new release has no `.dmg` yet, check back later, or use the previous version's for now.

## Windows

1. Unzip the download. Keep **disc-harbor-himd.exe** (the Hi-MD writer) in the same folder as **Disc Harbor.exe**.
2. Double-click **Disc Harbor.exe**. Windows may say *"Windows protected your PC"* because the program isn't signed by a known publisher: click **More info**, then **Run anyway**.
3. To keep it, click **Install on this computer** at the top right, then **Install**. It's copied into your own programs folder and added to the Start menu (and the desktop if you tick the box). No administrator password is needed. The downloaded folder can then be deleted.

You can also just run it from the unzipped folder without installing.

LP2 and LP4 need Microsoft's free *Visual C++ Redistributable (x86)*. Most computers already have it; if not, Disc Harbor says so and links to Microsoft's download.

**Uninstalling:** Windows Settings › Apps › Installed apps › Disc Harbor › Uninstall, or Disc Harbor's **Settings › This computer › Uninstall...**. Your music is never touched; you're asked whether to keep your settings.

## Linux

1. Unpack the download: `tar -xzf disc-harbor-*-linux-x86_64.tar.gz`
2. In the new folder, run `./install.sh`. It installs Disc Harbor for you alone (in `~/.local`), adds it to the applications menu, installs the LP2/LP4 encoder (atracdenc) next to it, and offers to add a USB permission rule so Disc Harbor can talk to MiniDisc recorders. That last part asks for your password once.

You can also run `./disc-harbor` straight from the folder.

The encoder uses the libsndfile library, which almost every Linux desktop already has (if not: `sudo apt install libsndfile1`). An atracdenc you installed yourself is kept.

**Uninstalling:** run `./uninstall.sh` from the unpacked folder. Your music is never touched.

## Mac

1. Open the `.dmg` and drag **Disc Harbor** onto **Applications**.
2. The first time, right-click (or Control-click) Disc Harbor in Applications, choose **Open**, then **Open** again. macOS asks this once because the app isn't from the App Store. On newer macOS, if there's no Open button: **System Settings › Privacy & Security › Open Anyway**.
3. When you first record a record or tape, macOS asks to let Disc Harbor use the sound input: choose **Allow**.

MiniDisc recorders need no driver on a Mac. LP2 and LP4 use the free [atracdenc](https://github.com/dcherednik/atracdenc) encoder, which comes inside the Mac app from version 0.1.13, so there's nothing to install (before that it had to be installed separately).

Not on a Mac: recording another app's sound. Also not on a Mac for now: writing PCM and ATRAC to Hi-MD discs. Hi-MD discs take "MP3 as is" only there; an experiment switch lets you try the rest on newer macOS versions (see [Hi-MD discs](Hi-MD-discs#sending)).

**Uninstalling:** drag Disc Harbor from Applications to the Bin. Your music is never touched.

## Updates

Disc Harbor looks on GitHub once a day for a newer version (turn this off in **Settings › Updates**, or press **Check now** there). Only the app's name and version are sent. When there's a new version, **Update available** appears at the top right and a window offers:

![The update window: Update now, What's new, Not now](images/update.png)

- **Update now** (Windows and Linux from 0.1.5, Mac from 0.1.13): downloads the new version, checks it against the release's checksums, puts it in place of this copy and starts Disc Harbor again. Your music and settings are kept. On Linux the included encoder is updated too; on a Mac the whole app is replaced. A Mac copy must be in **Applications** (or another folder of yours) to update itself: one opened straight from the download is run by macOS from a read-only hidden copy, and offers **Open the download page** instead.
- **What's new** opens the release page.
- **Not now** hides the notice until the next version.

**Update now waits while Disc Harbor is busy.** It's greyed out, with the reason shown, while music is being sent to a recorder, a recorder is changing its disc, a recording or CD rip is under way, Clean up library is changing files, or tags are being saved. Once that has finished, the button works.

After updating, the Log says "Disc Harbor was updated from X to Y", and the old copy is tidied away.

## Where your settings are kept

- Windows: `%APPDATA%\DiscHarbor`
- Linux: `~/.config/DiscHarbor`
- Mac: `~/Library/Application Support/DiscHarbor`

They hold your settings and the saved list of your music. To move to a new computer, copy that folder across before adding your music folders.
