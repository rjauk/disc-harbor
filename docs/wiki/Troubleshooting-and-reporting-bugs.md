# Troubleshooting and reporting bugs

## The recorder isn't found

- Check it's switched on, has a disc in, and is connected with a data USB cable (some cables only charge).
- **Windows:** the first time, press **Set up USB driver** and choose **Yes** when Windows asks. If no button appears, press **USB devices**: the recorder shows as "Unknown device" (problem code 28) with a **Set up driver** button. See [Connecting a recorder](Connecting-a-recorder).
- **Linux:** run `./install.sh` and accept the USB permission rule, then unplug the recorder and plug it in again.
- **Mac:** quit any other MiniDisc program, and close any browser tab using Web MiniDisc, as only one program can use the recorder at a time. If the recorder shows up but "couldn't be opened", set **Settings › App and updates › Activity log** to **Everything, step by step**, press **Connect**, and attach `activity.log` to a bug report: it says exactly what failed.
- Press **Connect** (or **Look for recorders**) again.
- A Hi-MD recorder with a Hi-MD disc doesn't connect as Net MD: it appears as a drive with a **Hi-MD mode** tab. See [Hi-MD discs](Hi-MD-discs).
- After plugging in, give it up to about 30 seconds: the recorder reads its disc first. **Find recorders** shows a "getting ready" card with a timer meanwhile.

## A Hi-MD Walkman stays at "getting ready"

If a Walkman in Hi-MD mode sits at "plugged in and getting ready" and never gets a tab, Windows may have given it the WinUSB driver (the one Net MD recorders use) instead of its own USB storage driver, so it can't become a drive. **Find recorders** then says **"(model) (Hi-MD mode) can't show up as a drive"**. Press **Put its own driver back** and choose **Yes** when Windows asks: Windows sets the Walkman up again as a drive, and its tab opens. Or plug it into a different USB socket (Windows keeps drivers for each socket separately). **USB devices** shows the same button next to the Walkman.

## LP2 and LP4 are greyed out

The encoder wasn't found. Hover over the greyed-out mode or the "How to turn on..." hint for what to do.

- **Windows:** install Microsoft's Visual C++ Redistributable (x86) from the link Disc Harbor shows.
- **Linux:** run `./install.sh` from the download again (it installs the encoder), or choose an atracdenc program in **Settings › Long play**. The encoder needs libsndfile (`sudo apt install libsndfile1`).

## Hi-MD

- **Linux says the disc is read-only:** Disc Harbor asks for your password to make it writable. If it still can't write, check the disc's record-protect tab is closed.
- **MP3 tracks don't play on the recorder:** only newer Hi-MD recorders (from about 2005) play MP3. Older ones list the tracks but can't play them. Use PCM or ATRAC3plus instead.
- **"Finish the disc" appears:** the last write wasn't confirmed by the recorder. Press it to confirm the disc as it is now.
- **Sending seems stuck at "Converting" or "Writing":** press **Cancel**; Disc Harbor now stops converting straight away, and stops the Hi-MD writer if it hasn't started writing yet, so **Disconnect** works again afterwards. To find out why it stuck, set **Settings › App and updates › Activity log** to **Everything, step by step**, try again, and attach `activity.log` to your report.
- **"Reading the file failed" for music in a network folder:** the network folder stopped answering. Disc Harbor waits and tries again for about half a minute before giving up; if it keeps happening, check the connection to the NAS, or copy that music to the computer.
- **Sending from a network folder is slow:** each track shows "Reading the music file" with how far it has got. When several tracks are sent, the next ones are read in the background while the one before is recorded, so only the first wait is a long one. The activity log says how fast the folder is reading (in KB/s).
- **Help › Open the Hi-MD log and backups** opens the Hi-MD log (`himd-log.txt`) and the track-list backups kept before each change.

## Update now is greyed out

Disc Harbor is busy: the reason is shown next to the button (music being sent, a recording or CD rip, a clean-up or tags being saved). It works once that has finished. See [Updates](Installing-and-updating#updates).

## Useful files

- **The Log** at the bottom of the window: press **Copy** to put it on the clipboard. If it's folded to one line, click that line or **Show log** first.
- **The activity log**: every step Disc Harbor takes, kept in files. **Help › Problems and support › Open the activity log**, or **Settings › App and updates › Open the log folder**. See [Activity log](Settings#activity-log).
- **crash.log**: if Disc Harbor ever crashes, it writes what happened to `crash.log` in its settings folder (`%APPDATA%\DiscHarbor` on Windows, `~/.config/DiscHarbor` on Linux).
- **Clean-up logs**: **Clean up library › Open the clean-up logs**.
- **Hi-MD log**: **Help › Open the Hi-MD log and backups**.

## Reporting a bug or asking for a feature

Press **Help › Report a bug or ask for a feature**, or go to the project's [issues page](https://github.com/rjauk/disc-harbor/issues) (a free GitHub account is needed).

1. Check the existing issues first: if someone has reported it already, add a 👍 or a comment to theirs.
2. Otherwise choose **New issue** and pick **Something isn't working** or **An idea or feature request**.
3. For a bug, say what you did, what you expected and what happened, your computer (Windows or Linux, which version) and recorder model, and paste the **Log**. If something hung or failed, attach `activity.log` too (see above). Screenshots help.

Please don't include private details such as e-mail addresses or keys. Disc Harbor is free and comes with no support, so there's no promise of a reply, but every report is read.
