# Hi-MD discs

A Hi-MD recorder (such as the MZ-NH700, MZ-NH900, MZ-RH910, MZ-RH10, MZ-NH1 or MZ-RH1) in **Hi-MD mode**, with a 1 GB Hi-MD disc or a standard disc formatted as Hi-MD, shows up on the computer as a drive. Disc Harbor finds it and gives it a tab marked **Hi-MD mode**. You can see what's on the disc, write music to it, rename, move, group and delete its tracks, copy them back to the computer, and erase it, on **Windows, Linux and Mac** (on a Mac from version 0.1.14; before that only "MP3 as is").

![A Hi-MD disc in Disc Harbor, with the PCM record mode chosen](images/himd.png)

Hi-MD writing is new: try it first with a disc whose music you have elsewhere.

## Record modes on Hi-MD

| Mode | Notes |
|---|---|
| **PCM** | Lossless, CD quality. About 94 minutes on a 1 GB disc. |
| **ATRAC3plus 352 kbps** | Near CD quality in much less space. |
| **LP2** (ATRAC3 132 kbps) and **LP4** (ATRAC3 66 kbps) | Hi-MD's own long-play modes. |
| **MP3 as is** | MP3 files go onto the disc exactly as they are: nothing is converted or lost. |

All of these play on Hi-MD players only. ATRAC3plus, LP2 and LP4 use the atracdenc encoder (included on Windows, Linux and Mac).

**MP3 as is:** only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3. Older ones like the MZ-NH700 list MP3 tracks but can't play them.

**Gapless albums** works in the ATRAC modes (not PCM or MP3). See [Sending music](Sending-music-to-a-MiniDisc#gapless-albums).

## Sending

Select music in My Music, choose the mode and press **Send**, just as for Net MD. The middle column shows the space needed and free in MB.

- **Windows** asks for permission (admin) once for each batch written, because the recorder's sign-off goes through Windows' disc commands. "MP3 as is" needs no permission.
- **Linux** usually opens the disc read-only. The first time you write, Disc Harbor asks for your password to make it writable. (`install.sh`'s permission rule covers Hi-MD recorders too.)
- **Mac** (from version 0.1.14) asks for an administrator's password once for each batch written, erase or finish. macOS has no way to send a USB disc the recorder's sign-in commands while it's mounted, so the writer unmounts the disc for a few seconds, talks to the recorder directly, then hands it back to macOS, which mounts it again. That happens twice per batch (signing in before writing, and signing the disc afterwards), so the disc briefly disappears from Finder; the tracks themselves are written onto the mounted disc as usual. "MP3 as is" needs no password. Hi-MD writing on a Mac is brand new: try it first with a disc whose music you have elsewhere, and if anything goes wrong, the Hi-MD log (**Help › Open the Hi-MD log and backups**) has every step.

At the end of each batch, Disc Harbor asks the recorder to confirm the disc ("Finishing the disc"). If that was ever interrupted, a **Finish the disc** button appears on the tab: it asks the recorder to confirm the disc as it is now.

## Editing the disc

Click a track to select it; Ctrl-click adds or removes one, and Shift-click selects a run. The buttons above the track list are the same as for a Net MD disc:

- **Rename** (or F2, or double-click a track): change a track's title.
- **Name from album...**: look the album up on MusicBrainz and name every track from it. A Hi-MD disc keeps accents.
- **Move up** and **Move down**: change a track's place on the disc.
- **Delete** (or the Del key): take the selected tracks off the disc. This can't be undone. When the deleted tracks were the last ones added, their space comes back straight away. The space of a track further up comes back once the tracks after it are deleted too, or the disc is erased: the music sits in one file on a Hi-MD disc, and Disc Harbor adds new tracks at its end.
- **Make group**: put tracks that sit together into a named group. Its name is shown above them. **Ungroup** takes the selected tracks' group away (the tracks stay).
- **Save to PC**: copy the selected tracks to a folder on this computer. PCM tracks are saved as WAV files, LP2 and LP4 as ATRAC3 WAV files, ATRAC3plus (Hi-SP, Hi-LP) as OMA files and MP3 tracks as the MP3 they were. This works with any Hi-MD recorder, for tracks recorded on the recorder and tracks sent from Disc Harbor.

Renaming, moving, grouping and deleting only change the disc's track list, so the recorder doesn't have to sign anything and Windows doesn't ask for permission. Right-click a track for **Rename...**, **Save to PC...** and **Delete**.

## Other buttons on the Hi-MD tab

- **Rename disc** (or click the disc's title): change the disc's title.
- **Erase disc**: erase every track and the title. Other files stored on the disc are kept. This can't be undone.
- **Label maker...**: print a J-card for the case and stick-on labels for the disc (see [Label maker](Label-maker)).
- **Make an SP disc...**: how to switch a recorder and disc back to standard MD format for SP, LP2 and LP4 (see [Sending music](Sending-music-to-a-MiniDisc#making-a-disc-that-plays-in-any-minidisc-player)).
- **Look for a Net MD recorder**: for a standard disc, once the recorder has switched to Net MD mode.
- **Open drive**: show the disc's drive in the file browser.
- **Disconnect**: when you've finished, press this so the recorder stops its disc and can be unplugged (like "Safely remove" in Windows). A card walks you through the end of the session: **Save and stop the disc** while the recorder finishes, then **Please check the recorder has finished finalising the disc** (its screen shows "Accessing" while it does this; press **It's finished** once that has gone), then **Unplug the recorder**, then **All done** when it has been unplugged (on Windows Disc Harbor notices this by itself; elsewhere press **Done**). It also says how many tracks were recorded this session. If Windows says the recorder is still in use, close any window showing its files and press **Try again**.

## Safety

Before each change, a copy of the disc's track list is kept on this computer. If the recorder can't be asked to sign the change, the disc is put back the way it was. Every Hi-MD write and erase is noted in a log. **Help › Open the Hi-MD log and backups** opens that folder.

## What isn't supported

- Copying back tracks that Sony's original software put on the disc with its own protection (OpenMG): Disc Harbor says it can't read their key.
- Old protected music libraries (OpenMG) from Sony's original software.

Disc Harbor uses full Hi-MD access without exploits: no firmware trick, no Zadig, and no special USB driver. The recorder stays a normal drive.

Writing is done by **disc-harbor-himd**, a small separate program that comes with Disc Harbor (it has its own licence, GPL-2.0-only). Keep it in the same folder as Disc Harbor.
