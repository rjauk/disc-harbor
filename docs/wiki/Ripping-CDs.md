# Ripping CDs

> Ripping CDs works on **Windows**, **Linux** and **Mac** (from version 0.1.13). On Linux the CD drive is `/dev/sr0` (and so on), which desktop users can normally read; if Disc Harbor says it isn't allowed to read the drive, add yourself to the `cdrom` group (`sudo usermod -aG cdrom $USER`), then log out and back in. On a Mac the drive is listed as "drive 1" (and so on), with its maker and model; if the Music app opens when a CD goes in, quit it before ripping.

Disc Harbor copies a music CD into My Music as FLAC or WAV files, with the album and track titles looked up on MusicBrainz and the cover from the Cover Art Archive. Ripping carries on in the background while you browse, listen and send.

![Ripping a CD named from MusicBrainz](images/rip.png)

## Ripping a CD

1. Open **My Music › Add › Rip a CD** and put the CD in the drive.
2. Choose the **CD drive** if you have more than one, and press **Read CD** (or **Look again** if no drive was found).
3. The titles are looked up on MusicBrainz:
   - if there are several **Editions**, pick the one that matches your CD;
   - if the CD isn't on MusicBrainz, the titles come from the CD itself (CD-Text), or you type them in.
4. Check the **Album**, **Artist**, **Year** and **Disc** number. Click the cover to choose a different picture from your computer.
5. Tick the tracks to rip (**All** / **None**). Each track's title and, if it differs from the album's, artist can be changed.
6. Press **Rip to My Music**, or **Rip and send to (your recorder)** to record the tracks onto the disc straight after ripping.

**Stop** stops after keeping the tracks already saved. **Eject** ejects the CD. When the CD is done you can put in the next one and press **Read CD**.

Only the CD's track layout is sent to MusicBrainz, nothing about you.

## Options

Under the track list, and in [Settings › Ripping CDs](Settings#ripping-cds):

- **Format**: **FLAC** (lossless: exactly the CD's sound in about half the space, with titles and cover inside the file) or **WAV** (uncompressed, larger, titles only in the file names).
- **Read every part of the CD twice**: compares two reads and re-reads anything that differs. Slower, but catches scratches.
- **Save in**: the folder ripped CDs go into.
- **File names**: a pattern, using `/` for folders and `{albumartist}`, `{artist}`, `{album}`, `{title}`, `{tracknumber}`, `{year}` and `{discnumber}`.
- In Settings: **Also save the cover as a picture next to the tracks**, and **Eject the CD when ripping is done**.
