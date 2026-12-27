# My Music

My Music, on the left of the window, is your music library. Until you add your own music it shows a few sample tracks so you can look around.

## Adding your music

Open the **Add** tab, then **Files and Folders**:

- **Add folder**: choose the folder your music is in (for example your music drive). Everything in it, and in the folders inside it, shows in My Music.
- **Add network folder** (Windows and Linux): music on a NAS or another computer. Type its address (for example `smb://nas/music` or `\\nas\music`), and a user name and password if the share asks for them, then press **Connect**. Disc Harbor connects again after a restart. The password is only used to connect and isn't saved. On a Mac, connect to the share in Finder first, then use **Add folder**.
- **Add files**: add single music files that aren't in a music folder. You can also drag files onto the window.
- **Remove** next to a folder stops showing it in My Music. Nothing is deleted.

Disc Harbor reads MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis and WAV files, and ATRAC files (which are sent to the disc as they are).

The **Add** tab also has [Rip a CD](Ripping-CDs) and [Line in](Recording-records-and-tapes).

## The saved library and Rescan

Disc Harbor remembers your music between runs, so it opens with the list ready without reading your folders again. Press **Rescan** after adding new music: it only reads files that are new or changed. Tracks show up as they're found, with the folder being looked in; **Stop** ends a rescan (for example if a network share has stopped answering) and keeps the list as it was. A reminder appears when the last rescan is getting old (how old is set in [Settings](Settings)). **Settings › Saved library › Re-read all music** forgets the saved list and reads every file's tags again.

## Browsing: four views

| View | Shows |
|---|---|
| **Artists** | Each artist, with their albums and tracks inside. Click the arrow to open one, or use **Open all** / **Close all**. |
| **Albums** | One row per album. |
| **Cover Art** | Your albums as covers. Scroll, drag or use the arrow keys to look through them; click a cover to bring it forward. Next to it: **Play**, **Select all** (to send or drag the album), **Send to disc** and **Edit...** (the album's tags). |
| **All tracks** | Every track in one list. |

![The Cover Art view](images/covers.png)

- **Search** (the box above the list) finds tracks by title, artist or album.
- The **letters** under the search box jump to artists or albums starting with that letter. Click or drag along them.
- **Hide compilations** (Artists view) leaves out the Compilations entry, so the list shows only artists with albums of their own. Compilations are still in Albums and Cover Art.
- **Songs on compilations** (Artists view) also lists each artist's songs on compilations, below their own albums.

## Selecting

- Click a track, album or artist to select it. **Shift-click** selects a range, **Ctrl-click** adds or removes one, and **Ctrl+A** selects all music.
- Double-click a track to send it to the disc.
- Drag the selection onto the disc to send it.

## Right-click menu

Right-click a track, album or artist for:

- **Listen** / **Pause**
- **Send to the disc**, **Select album**, **Send album to the disc**
- **Label maker for this album...** (on an album's name; in Cover Art, on its title or front cover): print a J-card or disc label for the album, filled in from its tags (see [Label maker](Label-maker))
- **Edit tags...** (see [Editing tags](Editing-tags))
- **Open file location**: show the file in your file browser
- **Delete...**: take the track or album out of My Music. The files are moved into Disc Harbor's Recycle Bin, not deleted, so it can be undone (see [Clean up library](Clean-up-library#the-recycle-bin)).

## Listen before you send

The player at the bottom of My Music plays the selected track on this computer: previous, play/pause, stop and next, a position bar (click or drag to jump), level meters and a volume slider.
