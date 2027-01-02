> **Beta software, free to use, with no support and no warranty.** Keep a backup of music you care about. Problems and ideas: [open an issue](https://github.com/rjauk/disc-harbor/issues/new/choose). See the [README](https://github.com/rjauk/disc-harbor#readme) for getting started.

## What's new in 0.1.23

- **Track names that suit the album.** Songs now go onto a standard MiniDisc under their own name ("Harbour Lights"), since on an album by one artist the disc's title can say who it's by. Songs from a compilation (an album by various artists, found from the tags or from an album whose songs are by different artists) are named "Artist - Title". When your selection has compilation songs, **Artist - Title for compilation songs** appears under the record mode to switch that off for a send. **Settings › Sending to disc › Track titles** has three choices: song name only, song name with the artist for compilations (the starting choice), or "Artist - Title" on every song.
- **Clear the selection.** A small **×** next to "N selected" in the middle column clears the songs you've picked.
- **Copy and paste work.** Text can be copied from the app and pasted into its boxes (Ctrl+C / Ctrl+V, or Cmd on a Mac), and the **Copy** buttons (for the log and the Help page) now really put the text on the clipboard.
- **Right-click on a Mac.** Right-clicking (a two-finger click, a mouse's right button, or Control-click) now opens the menus on tracks, albums and the disc.
- The Help page and messages no longer mention other MiniDisc programs.

Updating from 0.1.5 or later: press **Update now** when Disc Harbor says 0.1.23 is out (Windows and Linux, and on a Mac from 0.1.13 if Disc Harbor is in Applications). From 0.1.12 or older on a Mac, download the new `.dmg` and drag Disc Harbor onto Applications again.

## What was new in 0.1.22

- **A new look.** Disc Harbor has been redesigned: frosted-glass panels float over a softly lit background with faint disc-track rings, and the recorder logo glows beside the title. Every button now has its own hand-drawn icon (a pencil to rename, a bin to delete, a paper plane to send, arrows to move tracks), and the big **Send** button and the status light glow. With no recorder connected, the right-hand panel shows a picture of the recorder with a disc on its way in.
- **Clean up library, redesigned.** What to look for is now a row of tiles that light up when chosen. Before the first scan, the three steps (Scan, Tick what you want, Apply) are shown. Results are listed by kind with an icon and a ticked count beside each.
- **Settings and Help, redesigned.** Both have a heading with an icon, tabs with icons, and each group in its own card with an icon badge. In Help, setup steps are numbered circles and every feature in "What it can do" has its own icon and Guide link. Close them with the × or Esc.
- **Dialogs with icons.** Rename, delete, erase, the Recycle Bin warning, tag editing, the Label maker and the other windows show an icon for what they do, and their buttons have icons too.

## What was new in 0.1.21

- **On a Mac, Hi-MD discs are "MP3 as is" and viewing only, by default.** Tests on macOS 26 showed that macOS doesn't let programs take the recorder over for its signing commands, even for the administrator. Without those, PCM, ATRAC3plus, LP2 and LP4 can't be written. So on a Mac those formats are no longer offered and there's no password prompt. You can still see Hi-MD discs, rename and edit their tracks, copy tracks back to the Mac, and write MP3 files as they are. Write the other formats from Windows or Linux.
- **An experiment switch for newer macOS versions.** **Settings › Sending to disc › Experiment: Hi-MD Direct USB (Mac)** turns the Direct USB route back on, so it can be tried again when Apple releases new versions of macOS. It's off by default.

## What was new in 0.1.20

- **Hi-MD writing on a Mac: a new way of reaching the recorder.** The USB helper now takes the recorder over with Apple's newer USB toolkit (IOUSBHost) instead of the older one that macOS 26 kept refusing. The new toolkit can set the recorder up so that macOS's own storage driver isn't allowed back on it, which is what defeated the last attempts, and it then opens the recorder's connection for Disc Harbor alone. If that toolkit can't open the recorder at all, the helper falls back to the old way. Every step goes into the Hi-MD log as before, and afterwards the helper waits for macOS to take the recorder back so the disc mounts again.

## What was new in 0.1.19

- **Hi-MD writing on a Mac: holding on to the recorder.** The 0.1.18 log showed macOS refusing at the very first step of opening the recorder's data connection. Disc Harbor's helper asked macOS to take the recorder over, then closed the connection it had asked through, which most likely ended the take-over straight away. The helper now keeps that connection open for the whole job and carries on through it.
- **No more "Disk Not Ejected Properly" from a failed attempt.** In 0.1.18, when the helper set the recorder up afresh, macOS's own storage driver grabbed it again, and the disc briefly appeared and vanished, which made macOS show that warning. If macOS's driver comes back now, the helper stops there and gives the recorder back properly.

## What was new in 0.1.18

- **Hi-MD writing on a Mac: opening the recorder's connection.** 0.1.17 took the recorder over and gave the disc back properly, but macOS then refused to open the recorder's data connection ("no resources", error -536870210). The helper now tries three ways, one after another: as before, with a backup that opens the connection directly through macOS instead of through the USB library; then after setting up the recorder's USB configuration afresh, in case the connection still belonged to macOS's own removed driver; then after letting go of the device. Each step's answer from macOS goes into the Hi-MD log, so if it still fails, the log shows exactly which step refused.

## What was new in 0.1.17

- **Hi-MD writing on a Mac: taking the recorder over, third try.** The 0.1.16 log showed what macOS 26 really does when Disc Harbor's helper takes the recorder over: the recorder stays the same USB device and macOS simply takes its own drivers off it. 0.1.16 was waiting for a new device that never came, and gave up with "macOS didn't hand the recorder over (it didn't re-enumerate)". The helper now also accepts the recorder once macOS's drivers have stayed off it for a moment, then connects to it. If connecting fails, it tries again after letting go of the device, in case holding the device stops its interface from being opened.
- **The disc comes back after a failed take-over.** In 0.1.16, when the take-over failed, the recorder was left without its drivers, so the disc never mounted again until the recorder was unplugged. Now the helper always gives the recorder back to macOS.

## What was new in 0.1.16

- **Hi-MD writing on a Mac: taking the recorder over, second try.** In 0.1.15, LP2, LP4, ATRAC3plus and PCM still failed on a Mac with "Couldn't claim the recorder's interface" (MP3 was fine, because MP3 doesn't need the recorder's commands). macOS swaps the recorder for a fresh USB entry when Disc Harbor's helper takes it over, and the helper went on using the old entry, which was on its way out. Now it waits for the new one (up to 20 seconds) and uses that, tries again with whatever is newest if the first go fails, and notes in the Hi-MD log which entries were on the port and which macOS drivers were attached, so any remaining problem can be pinned down.
- **Less seeking on a Mac while writing Hi-MD.** Each time the helper gives the recorder back, macOS mounts the disc afresh, and Spotlight and the file-events log used to read through it again. That was the repeated seeking you could hear. Disc Harbor now puts macOS's two standard "leave this disc alone" marker files on the disc (the recorder ignores them).
- **The same dark look everywhere.** On a computer set to Light mode (usual on a Mac), some windows such as Help, text boxes and faint text came out in a light style among the dark panels, with little contrast. Disc Harbor now always uses its own dark colours, whatever the computer's setting.

## What was new in 0.1.15

- **Hi-MD writing on a Mac, fixed.** In 0.1.14, writing PCM or ATRAC to a Hi-MD disc on a Mac stopped straight after the password with "Couldn't open the Hi-MD folder: Operation not permitted". macOS's privacy protection for removable discs applies even to the administrator: the writer, started as administrator, no longer had the permission you gave Disc Harbor to use the disc. Now the writer keeps running as you (with Disc Harbor's permission), and only a small USB helper runs as administrator, to take the recorder over for its commands and give it back. It never touches the disc's files. macOS still asks for the password once per batch. The helper's steps are copied into the Hi-MD log.

## What was new in 0.1.14

- **Hi-MD writing on a Mac.** PCM, ATRAC3plus, LP2 and LP4 can now be written to Hi-MD discs on a Mac, and Hi-MD discs erased and finished there, not just "MP3 as is". macOS has no way for a program to send a USB disc the recorder's own sign-in commands while the disc is mounted, so Disc Harbor's Hi-MD writer (after macOS asks for an administrator's password) unmounts the disc for a few seconds, talks to the recorder directly over USB, and gives it back to macOS, which mounts it again. It does that twice per batch, once to sign in before writing and once to sign the disc afterwards. The music itself is written onto the mounted disc by macOS as usual. Every step is noted in the Hi-MD log. This is brand new and hasn't been tried on a real Mac yet: try it first with a disc whose music you have elsewhere.

## What was new in 0.1.13

- **LP2 and LP4 on a Mac with nothing to install.** The atracdenc encoder now comes inside the Mac app, for Apple-silicon and Intel Macs, with libsndfile (which it needs to read music) built in. Before, it had to be built and installed separately.
- **Rip CDs on a Mac.** Ripping now works on a Mac too, with everything it does elsewhere: the drive listed by its maker and model, the track list and CD-Text, the MusicBrainz names and cover, reading every part twice to catch read errors, "Rip and send", and Eject. If the Music app opens when a CD goes in, quit it before ripping.
- **Update now on a Mac.** From this version on, a Mac can update itself like Windows and Linux: Disc Harbor downloads the new version, checks it, puts it in place of the old one and starts again. It needs the app dragged into Applications (or another folder of yours) first, not run straight from the download. This version itself still has to be downloaded by hand.

## What was new in 0.1.12

- **Net MD recorders connect on a Mac.** macOS leaves a recorder with no driver "unconfigured", so Disc Harbor could see it but not open it, and then kept opening a new tab for it every two seconds (a Sharp IM-DR400 on an M1 MacBook Air). Disc Harbor now chooses the recorder's USB configuration itself before connecting, and recognises a recorder by its USB port on a Mac, so a recorder that restarts is no longer taken for a new one. If a recorder still can't be opened, the activity log now says exactly why (on every system).

## What was new in 0.1.11

- **Disc labels fit better.** The usual disc label is now 70 × 66 mm (was 65 mm high), and its cut-out for the shutter and recess labels starts 23.5 mm from the top and ends 5 mm from the bottom. The shutter (26 × 18 mm) and recess (25 × 17 mm) labels are the same size as before. Labels saved with the old usual sizes move to the new ones; labels whose sizes you changed yourself are kept as they are.
- **The user guide is up to date** with everything new in 0.1.10: editing and copying back Hi-MD discs, how long a recorder takes to appear, discs loading by themselves, disconnecting with several recorders, and what to do if a Hi-MD Walkman stays at "getting ready". See the [user guide](https://github.com/rjauk/disc-harbor/wiki).
- **The Mac download is no longer left out when GitHub has no Mac free.** It's added to the release by itself once a Mac is available, sometimes a few hours later.

## What was new in 0.1.10

- **Edit Hi-MD discs like Net MD discs.** The Hi-MD tab now has the same track tools: **Rename**, **Name from album...**, **Move up**, **Move down**, **Delete**, **Make group**, **Ungroup** and **Save to PC**. Select tracks with a click, Ctrl-click or Shift-click; Del and F2 work too. Groups show as headings in the track list. These edits only change the disc's track list, so Windows doesn't ask for permission. Deleting the most recently added tracks frees their space straight away.
- **Copy Hi-MD tracks back to the computer.** **Save to PC** works with every Hi-MD recorder, not just the MZ-RH1: PCM comes back as a WAV file, LP2/LP4 as an ATRAC3 WAV file, Hi-SP/Hi-LP as an OMA file and MP3 as the MP3 it was. Several tracks can be saved at once.
- **Knowing a new recorder is on its way.** A recorder can take up to about 30 seconds to show up after it's plugged in, while it reads its disc. **Find recorders** now says so, with a dot showing it's watching. As soon as the recorder appears on USB, a card says it's getting ready, with a timer, until its tab opens. The activity log notes how long each one took.
- **Disconnecting with several recorders.** Each recorder you disconnect gets its own end-of-session card, named after it and placed side by side with any others. Disconnecting one recorder no longer replaces another's card, and it never touches a recorder that's still recording.
- **Net MD discs load by themselves.** If a recorder connects while it's still reading its disc, the disc now appears by itself once it's ready, with no need to press **Reload disc**. Putting a new disc in loads it too, and taking a disc out clears the track list.
- **A Hi-MD Walkman stuck on the wrong driver is spotted.** If Windows has put the Net MD driver (WinUSB) on a Walkman in Hi-MD mode, it can never become a drive, so it used to sit at "getting ready" for ever. Find recorders now says so and offers **Put its own driver back** (Windows asks for permission once). Disc Harbor no longer offers to set up a driver for a Walkman in Hi-MD mode, which is what could cause this.
- **The end-of-session card says "Please check (recorder) has finished finalising the disc"**, and that it can then be unplugged safely.
- **LP4 tracks saved from a Net MD disc** are now marked as joint stereo in their WAV file, as LP4 is, so other players decode them properly.
- **A clear end to each session.** Pressing **Disconnect** opens a card that walks you through finishing up: the recorder saving and stopping its disc, then waiting while the recorder finalises the disc (its screen shows "Accessing"), then when it's safe to unplug, then "All done" once it's unplugged, with how many tracks were recorded. A Hi-MD Walkman left plugged in with its disc stopped is no longer reported as "a Sony device without a driver" error; the log says plainly what's happening instead.
- **Copes with a slow or patchy network folder.** When several tracks are sent, the music for the next one or two is read in the background while the track before is converted or recorded, so a slow NAS no longer holds up every track (Net MD and Hi-MD). While a file is read, the track shows "Reading the music file" with how far it has got. If the network drops out for a moment, Disc Harbor waits and tries again for about half a minute before giving up. The activity log notes when a folder is reading slowly, and when each Net MD track is recorded.
- **No more read error at the end of network files.** On Linux, network folders answer "Invalid argument" when asked to read at the very end of a file. Disc Harbor now treats that as the end of the file, so sending and previewing don't fail or pause there.
- **Clearer finishing step on Hi-MD.** While the recorder saves the music onto the disc and signs it (it can take half a minute), the window says so, and the activity log times each step.

## What was new in 0.1.9

- **Hi-MD sends no longer get stuck.** On Linux, sending a track from a network folder in LP4 or ATRAC3plus could sit at "Converting 0%", with Cancel stuck at "Cancelling" and Disconnect refused until the app was closed. Music is now read in full before converting, trying again if a network folder stops answering for a moment. Cancel stops converting straight away, and also stops the Hi-MD writer if it hasn't begun writing (or is still waiting for your password). Disconnect works again as soon as the send has ended, however it ended. The track shows what it's doing: "Reading the music file", then "Encoding to LP4".
- **An activity log.** A file recording each step Disc Harbor takes (music folders being checked, network folders connecting, music being read and encoded, the Hi-MD writer starting and how far it got, cancels, errors), for working out problems afterwards. Choose how much it records in **Settings › App and updates › Activity log**, from errors only to everything. It's kept small: the newest five files of up to 2 MB each. **Open the activity log** is in Help › Problems and support.

## What was new in 0.1.8

- **New music shows up while a rescan runs.** Adding a folder (such as a NAS) to a library that already has music used to show the new tracks only when the whole check had finished, which could take half an hour on a big share. Now new and changed tracks appear in My Music as they're found, a batch twice a second, and **Stop** keeps everything found so far.
- **Settings in tabs.** Settings is split into **My Music**, **Sending to disc**, **Ripping CDs** and **App and updates**, instead of one long list.
- **Help in tabs, linked to the user guide.** Help has **Getting started**, **What it can do**, **Hi-MD discs** and **Problems and support** tabs, an **Open the user guide** button, and links to the matching [user guide](https://github.com/rjauk/disc-harbor/wiki) page for each feature.
- **A log that folds away.** **Hide** folds the log at the bottom to one line for more room, which helps on laptop screens (it starts folded on short screens). The latest news stays on that line, new errors show there in red with a count, and clicking it opens the whole log again.

## What was new in 0.1.7

- **Labels for any album in My Music.** Right-click an album's name (in the Albums or Artists view, or its title or front cover in Cover Art) and choose **Label maker for this album...**. The J-card and disc label are filled in from the album's tags: the album, artist, track list with times, "CD 1"/"CD 2" headings on multi-CD albums, each track's artist on compilations, and the cover. Each album's design is kept.
- **Fill, whole picture.** A new choice for the J-card's front and the disc label: the whole cover is shown, so lettering near its edges isn't cut off, and the gaps around it are filled with the cover's own edges, softly blurred so it blends in. "Fill the front" and "Fill the label" are still there and are still the default.
- **You can see the cover search working.** While the Label maker looks for a cover there's a spinner, what it's doing (looking in your music, searching MusicBrainz and the Cover Art Archive, downloading), a seconds counter and **Stop looking**, plus a badge over the preview.
- **Network folders.** **Add network folder** on My Music's Add tab adds music from a NAS or another computer by its address (`smb://nas/music` or `\\nas\music`), with a user name and password if the share needs them, and connects again after a restart (Windows and Linux).
- **Faster, stoppable rescans.** Tracks show up as they're found, with the folder being looked in, and **Stop** ends a rescan of a share that has stopped answering.
- **Rip CDs on Linux.** Ripping CDs (named from MusicBrainz, CD-Text, the double-read check and Eject) now works on Linux too.
- **Better line-in recording on Linux.** Each input and connector (Line In, Microphone) is listed as the desktop's sound settings show it, with its input volume beside the level meter, and everything the computer plays can be recorded. It needs `pactl` and `parec` (`pulseaudio-utils`).

These are new and haven't been tested on many computers yet, especially network folders and CD ripping and recording on Linux. Please [open an issue](https://github.com/rjauk/disc-harbor/issues/new/choose) if something doesn't work.

## What was new in 0.1.6

- **Label maker.** A new **Label maker...** button on the recorder's tab makes printed labels for the disc in the recorder, so a mix you made yourself gets a label like a shop-bought album:
  - **J-cards** for the MiniDisc case: the cover on the front, "Artist - Album" on the spine and the track list on fold-out panels, in four common styles (standard, one or two fold-outs, front only).
  - **Disc labels** to stick on the disc: a 70 × 65 mm main label with a cut-out for the shutter, and matching labels for the shutter and the recess below it. The picture carries on across all three.
  - **Filled in for you** from the disc: the album and artist, the track list with times and groups, the cover (from your music, or from the Cover Art Archive at up to 1200 pixels) and colours to match it. Every part can be switched off or changed, and each disc's design is kept.
  - **Print several at once**: labels for many discs share an A4 or US Letter page, with cut lines and fold marks, printed from your PDF viewer or saved as a PDF. J-cards and disc labels have a sheet each, as they go on different paper.
- **The Mac version is back.** GitHub has Macs to build on again, so there's a Mac download (`.dmg`, Apple silicon and Intel, macOS 11 or newer) for the first time since 0.1.2. LP2/LP4 on a Mac needs the free atracdenc encoder installed (see the Read me in the download).
- **User guide.** There's now a full [user guide on the wiki](https://github.com/rjauk/disc-harbor/wiki), with a page for each part of Disc Harbor.
- **"Recycle Bin" everywhere.** What Clean up library and deleting tracks set aside is now called Disc Harbor's Recycle Bin throughout, with **Empty Recycle Bin** to delete it for good.

## What was new in 0.1.5

- **Update now.** When a newer version is out, the update window has an **Update now** button (Windows and Linux). Disc Harbor downloads the new version, checks it arrived intact, puts it in place of the old one and starts again; your music and settings are kept. It only runs while nothing is happening: if music is being sent, a recording or CD rip is under way, or files are being changed, it says what it's waiting for. This works from 0.1.5 onwards, so this time please download 0.1.5 by hand.
- **Hi-MD writing on Linux.** Disc Harbor can now write to Hi-MD discs on Linux (PCM, MP3 as is, and ATRAC3plus/LP2/LP4 with the encoder). Linux usually opens the disc read-only, so the first time it asks for your password to make it writable. Run **./install.sh** from the new download so the recorder rules are brought up to date.
- **Honest progress on Linux.** The progress bar follows what actually reaches the disc, instead of racing to 99% and then waiting a long time before "Finishing the disc".
- **LP2/LP4 encoder included on Linux.** The free atracdenc encoder now comes with the Linux download, and **./install.sh** sets it up (a copy you installed yourself is left alone). Where no encoder is found, a small "How to turn on…" hint explains what to do.

## What was new in 0.1.4

**Windows and Linux only this time.** The Mac version is temporarily removed from new releases because GitHub's build service kept having no Mac free to build on. The last Mac download is in [0.1.2](https://github.com/rjauk/disc-harbor/releases/tag/v0.1.2). (0.1.3 was never published for the same reason; everything planned for it is here.)

- **Gapless albums.** Tracks that follow on in an album (live albums, DJ mixes, classical) can now play straight through with no gap or click. Turn on **Gapless albums** under the record mode; it's off unless you switch it on. It works in SP, LP2 and LP4 on Net MD, and in the ATRAC formats on Hi-MD.
- **MP3 as is on Hi-MD.** MP3 files can go onto a Hi-MD disc exactly as they are, with no conversion, so nothing is lost. Windows doesn't ask for an administrator. Only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3; older ones like the MZ-NH700 list the tracks but can't play them.
- **Linux fixes.** **Add folder** and **Add files** no longer crash on Linux. Net MD recording works from Linux too.
- **Crash notes.** If Disc Harbor ever crashes, it writes what happened to `crash.log` in its settings folder, so it can be attached to a bug report.

Known issue (fixed in 0.1.5): on Linux, the Hi-MD disc was usually opened read-only, so "MP3 as is" couldn't write to it.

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
| Mac (macOS 11+, Apple silicon or Intel) | `DiscHarbor-…-macos.dmg` | Open it and drag **Disc Harbor** to Applications; the first time, right-click it and choose **Open**. |

Each download has a **Read me** with the details. `SHA256SUMS.txt` lets you check a download arrived intact.

LP2/LP4 is included on Windows and Linux (on a Mac, install atracdenc). SP works everywhere. Hi-MD discs can be viewed and written to on Windows and Linux (on a Mac: viewed, and "MP3 as is" written) by Disc Harbor's Hi-MD writer (`disc-harbor-himd`), a small separate program in every download with its own licence, GPL-2.0-only (see [LICENSES.md](https://github.com/rjauk/disc-harbor/blob/main/LICENSES.md)). Hi-MD writing is new: try it first with a disc whose music you have elsewhere.

`atracdenc-0.2.3-source.tar.xz` is the source code of the atracdenc encoder carried in the Windows and Linux downloads (LGPL-2.1).
