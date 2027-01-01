# Clean up library

**Clean up library** (at the top of My Music) looks through your music for messy names, split albums, duplicates, missing covers and empty folders, and suggests fixes. **Nothing changes until you press Apply, and everything can be undone.**

![Clean up library: suggestions to tidy names, albums, covers and folders](images/cleanup.png)

## Using it

1. Choose what to look for under **Look for**: click a tile to turn it on (it lights up blue with a tick) or off.
   - **Artist spellings**: checked on MusicBrainz
   - **Missing albums**: found on MusicBrainz (about one a second, so this takes a while)
   - **Album covers**: from the Cover Art Archive
   - **Empty folders**
   - **Sort into folders**: Artist \ Album \ 01 - Title (off until you choose it)
2. Press **Scan library** (or **Scan again**). Before the first scan the window shows the three steps: Scan, Tick what you want, Apply. The suggestions are then listed by kind under **Found** on the left, each with its icon and how many are ticked; click a kind to see its suggestions and what it does.
3. Tick the fixes you want. Some are ticked for you; the ones that need a check aren't. The tick box beside a kind ticks or unticks all of them.
4. Press **Apply N fixes**. Tags are changed first, then duplicates, moves and empty folders. Each changed file is checked on a copy before it replaces the original.

**Undo last clean-up** puts back every change the last clean-up made. **Clean-up logs** shows the record of each clean-up.

## What it suggests

| Kind | What's fixed |
|---|---|
| **Garbled text** | Names saved with the wrong character set ("Donâ€™t" instead of "Don’t") or with web codes ("&amp;"). |
| **Junk in artist names** | Symbols or playlist numbers at the start ("07. Mumford & Sons"). |
| **Same artist, different spellings** | "Blink 182" / "blink-182", "and" / "&": all changed to one spelling (the most used one, or MusicBrainz's). |
| **Titles that look like file names** | "05_Missing_You": the number moves to the track number and underscores become spaces. |
| **CD numbers in album names** | "Album (Disc 2)": the number moves into the CD number tag, so a set shows as one album. |
| **Untidy album names** | Album names copied from a download's folder name, doubled spaces and similar slips. |
| **One album shown as several** | Different spellings of one album, or some of its tracks in another folder: made into one album. |
| **Albums found on MusicBrainz** | Songs with no album: the album and track number are filled in when the title, artist and length all match. |
| **Songs an album is missing** | Songs an earlier clean-up moved to the Recycle Bin although their album has no other copy: moved back into the album. |
| **Different songs with the same tags** | Files that a tagging program gave the same title although they're different recordings: marked so they stop passing as one song. |
| **Duplicate tracks** | The same song more than once: the better copy is kept (lossless first, then the bigger file) and the others go to the Recycle Bin. |
| **Empty folders** | Folders with no music left. Leftover pictures and hidden files go to the Recycle Bin; the folders are removed. |
| **Sort into Artist \ Album folders** | Moves each album into Artist \ Album \ 01 - Title. Compilations go into "Compilation Albums". |
| **Album covers** | Albums with no cover: the front cover is found on the Cover Art Archive and saved as cover.jpg in the album's folder. |

## The Recycle Bin

Clean up library never deletes music straight away. Duplicate copies, leftovers from empty folders, and tracks or albums you delete from My Music go to **Disc Harbor's Recycle Bin**: a folder called `_Set aside by Disc Harbor` in your music folder. (Network drives have no Recycle Bin of their own, so Disc Harbor keeps its own.) My Music leaves out what's in it.

- **Open the Recycle Bin** shows what's in it.
- **Undo last clean-up** puts back what the last clean-up (or delete) moved there.
- **Empty Recycle Bin...** deletes everything in it **for good**. You're shown how many files and how much space first, and asked to confirm. This can't be undone: the files don't go on to the computer's own Recycle Bin, and Undo can't bring them back afterwards. If you're not sure, open the Recycle Bin and look first.
