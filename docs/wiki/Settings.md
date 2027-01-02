# Settings

Open **Settings** with the **gear** button at the top right. Changes are saved as you make them; close it with the **×** at its top right (or Esc). The settings are on four tabs, and each group of settings sits in its own card with an icon:

![Settings: the My Music tab, with the Music folders and Saved library cards](images/settings.png)

| Tab | What's on it |
|---|---|
| **My Music** (music note) | Your music folders and the saved library |
| **Sending to disc** (paper plane) | How tracks are titled on the disc, and the LP2 / LP4 encoder |
| **Ripping CDs** (CD) | Where ripped CDs go, their file names and format |
| **App and updates** (up arrow) | Installing (Windows), updates, the activity log, and supporting Disc Harbor |

## My Music

### Music folders

The folders shown in My Music. **Remove** stops showing one (nothing is deleted). Add folders on [My Music](My-Music)'s **Add** tab. Single files added by hand are counted here, with **Remove them**.

### Saved library

Disc Harbor remembers your music between runs.

- **Check the music folders for changes every time the app starts**: off is best for large libraries; the folders are then only read when you press Rescan.
- **Suggest a rescan when the last one is more than N days old**.
- **Re-read all music**: forget the saved library and read every file's tags again.

## Sending to disc

### Track titles

How songs are named on a standard MiniDisc. On an album by one artist, the disc's title can say who it's by, so the songs only need their names. Pick one:

- **Song name only**: "Harbour Lights".
- **Song name, with the artist for compilations** (recommended, and the starting choice): just the song's name, except for songs from a compilation, which become "Artist - Title" so you can see who sings each one.
- **Artist - Title on every song**: "The Night Ferries - Harbour Lights".

A song counts as being from a compilation when its tags say so (the compilation mark, or "Various Artists" as the album artist), or when its album in your library has songs by different artists. Songs picked on their own from a compilation still count. Hi-MD discs keep the artist separately, so this is for standard MiniDiscs.

### Long play (LP2 / LP4)

LP2 and LP4 are encoded with atracdenc, which comes with Disc Harbor on Windows, Linux and Mac. This section says which encoder is in use. **Use a different encoder program** lets you choose another atracdenc (**Browse...**), and **Use built-in** goes back to the included one.

If no encoder is found, hover over the message for how to get one. On Windows, LP2/LP4 also needs Microsoft's free Visual C++ Redistributable (x86); a link appears if it's missing.

## Ripping CDs

Where ripped CDs are saved (**Change...**), the **File names** pattern, the **Format** (FLAC or WAV), **Read every part of the CD twice to catch read errors**, **Also save the cover as a picture next to the tracks**, and **Eject the CD when ripping is done**. See [Ripping CDs](Ripping-CDs).

## App and updates

### This computer (Windows)

Install Disc Harbor on this computer (Start menu and, if you like, desktop shortcut), open the installed copy, or **Uninstall...**. See [Installing and updating](Installing-and-updating).

### Updates

- **Tell me when a new version of Disc Harbor is out**: looks at the Disc Harbor page on GitHub once a day. Nothing about you or your music is sent.
- **Check now** looks straight away.
- **Update to X...** opens the update window with **Update now** (Windows, Linux and Mac). See [Updates](Installing-and-updating#updates).

### Activity log

A file recording what Disc Harbor does, step by step: recorders appearing on and going from USB (and how long each took to open its tab), discs loading, music folders being checked, network folders connecting, music being read and converted, the Hi-MD writer starting and how far it got, cancels, and every message from the log at the bottom of the window. It's there for working out problems afterwards, even after the app has been closed.

- **Record** chooses how much goes in: **Errors only**, **Errors and warnings**, **Errors, warnings and what happens** (the usual), or **Everything, step by step** (for finding a problem; set it back afterwards).
- **Open the log folder** shows the files. The current one is `activity.log`; at 2 MB it's renamed `activity.1.log` and a new one started, keeping the newest five (about 10 MB at most).

The logs are in the `logs` folder of Disc Harbor's settings folder (`%APPDATA%\DiscHarbor\logs` on Windows, `~/.config/DiscHarbor/logs` on Linux).

### Support Disc Harbor

Disc Harbor is free. **Buy me a coffee** if you'd like to support it.
