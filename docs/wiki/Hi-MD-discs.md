# Hi-MD discs

A Hi-MD recorder (such as the MZ-NH700, MZ-NH900, MZ-RH910, MZ-RH10, MZ-NH1 or MZ-RH1) in **Hi-MD mode**, with a 1 GB Hi-MD disc or a standard disc formatted as Hi-MD, shows up on the computer as a drive. Disc Harbor finds it and gives it a tab marked **Hi-MD mode**. You can see what's on the disc, write music to it, rename it and erase it, on **Windows and Linux**.

![A Hi-MD disc in Disc Harbor, with the PCM record mode chosen](images/himd.png)

Hi-MD writing is new: try it first with a disc whose music you have elsewhere.

## Record modes on Hi-MD

| Mode | Notes |
|---|---|
| **PCM** | Lossless, CD quality. About 94 minutes on a 1 GB disc. |
| **ATRAC3plus 352 kbps** | Near CD quality in much less space. |
| **LP2** (ATRAC3 132 kbps) and **LP4** (ATRAC3 66 kbps) | Hi-MD's own long-play modes. |
| **MP3 as is** | MP3 files go onto the disc exactly as they are: nothing is converted or lost. |

All of these play on Hi-MD players only. ATRAC3plus, LP2 and LP4 use the atracdenc encoder (included on Windows and Linux).

**MP3 as is:** only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3. Older ones like the MZ-NH700 list MP3 tracks but can't play them.

**Gapless albums** works in the ATRAC modes (not PCM or MP3). See [Sending music](Sending-music-to-a-MiniDisc#gapless-albums).

## Sending

Select music in My Music, choose the mode and press **Send**, just as for Net MD. The middle column shows the space needed and free in MB.

- **Windows** asks for permission (admin) once for each batch written, because the recorder's sign-off goes through Windows' disc commands. "MP3 as is" needs no permission.
- **Linux** usually opens the disc read-only. The first time you write, Disc Harbor asks for your password to make it writable. (`install.sh`'s permission rule covers Hi-MD recorders too.)

At the end of each batch, Disc Harbor asks the recorder to confirm the disc ("Finishing the disc"). If that was ever interrupted, a **Finish the disc** button appears on the tab: it asks the recorder to confirm the disc as it is now.

## Other buttons on the Hi-MD tab

- **Rename disc** and **Rename...** (right-click a track): change the disc's or a track's title.
- **Erase disc**: erase every track and the title. Other files stored on the disc are kept. This can't be undone.
- **Label maker...**: print a J-card for the case and stick-on labels for the disc (see [Label maker](Label-maker)).
- **Make an SP disc...**: how to switch a recorder and disc back to standard MD format for SP, LP2 and LP4 (see [Sending music](Sending-music-to-a-MiniDisc#making-a-disc-that-plays-in-any-minidisc-player)).
- **Look for a Net MD recorder**: for a standard disc, once the recorder has switched to Net MD mode.
- **Open drive**: show the disc's drive in the file browser.
- **Disconnect**: when you've finished, press this so the recorder stops its disc and can be unplugged (like "Safely remove" in Windows).

## Safety

Before each change, a copy of the disc's track list is kept on this computer. If the recorder can't be asked to sign the change, the disc is put back the way it was. Every Hi-MD write and erase is noted in a log. **Help › Open the Hi-MD log and backups** opens that folder.

## What isn't supported

- Copying protected tracks off Hi-MD discs.
- Old protected music libraries (OpenMG) from Sony's original software.
- Writing PCM and ATRAC on a Mac ("MP3 as is" works there).

Disc Harbor uses full Hi-MD access without exploits: no firmware trick, no Zadig, and no special USB driver. The recorder stays a normal drive.

Writing is done by **disc-harbor-himd**, a small separate program that comes with Disc Harbor (it has its own licence, GPL-2.0-only). Keep it in the same folder as Disc Harbor.
