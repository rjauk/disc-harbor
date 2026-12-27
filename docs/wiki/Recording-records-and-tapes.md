# Recording records and tapes

**My Music › Add › Line in** records a record, a tape or any other player plugged into this computer (or, on Windows, an app playing music on it). Disc Harbor cuts the recording into tracks, names them, and saves them into My Music, ready to send to a MiniDisc.

![Recording a record from the line-in, cut into tracks](images/record.png)

## 1. Choose what to record from

- **Record from**: a line-in, microphone or USB turntable or deck. You can also record everything the speakers play, and on Windows one app (as in Windows' Volume Mixer).
- **Look again** after plugging in a USB turntable or deck, or after starting an app playing.
- **Hear it through the speakers** plays the input through this computer while it records.
- **Sound settings** opens the computer's recording settings (on Windows, Windows' recording settings; on Linux, the desktop's sound settings), to set the input's level.
- **Input volume** (Linux): the input's own volume, as in the desktop's sound settings. On Linux each input and connector (such as Line In and Microphone) is listed separately. Recording on Linux uses `pactl` and `parec` from `pulseaudio-utils`; if they're missing, Disc Harbor says so.
- **Level**: play the loudest part. It should reach the amber, never the red. If it says "Too loud", turn the level down.

When recording an app, keep its volume up: a quiet app records quietly. When recording everything the speakers play, turn notification sounds off.

## 2. Say what you're playing (optional)

Type the **Artist** and **Album** and press **Find**. Pick your **Edition** (records and tapes are listed first; editions can have different tracks or a different order). Then choose **Playing: All**, **Side A** or **Side B**, or open **The album's tracks** and tick the ones you'll play.

With an album chosen, the tracks are cut to its track lengths and named for you. Not sure what it is? Leave it empty: the tracks are cut at the quiet gaps and can be named by their sound afterwards. **Clear** forgets the album.

## 3. Record

- **● Record** starts recording now. Then start the record or tape.
- **◎ Line Sync** waits for the sound: recording starts by itself as soon as the music begins, keeping the second before it so nothing is cut off.
- At the end of a side, **turn it over**: the recording carries on. **Pause** makes what follows count as a new side; then **Carry on** resumes, or **◎ Line Sync** carries on by itself as soon as the sound starts again.
- **Stop after a minute of quiet** ends the recording by itself.
- **■ Stop** finishes recording and cuts it into tracks.

While recording, the panel shows which album track is playing and how far through the album you are. If the music carries on past the album's end, what follows is kept as extra tracks, cut at their gaps.

## 4. Check the tracks

The recording is shown as a strip, with lines where it was cut.

- **Drag a line** on the strip to move a cut.
- **Shortest gap between songs** and **Cut again** re-cut the recording with a different gap length (changes made by hand are lost).
- For each track: listen to the first or last 6 seconds, move its start half a second earlier, and change its title and artist.
- **Name the tracks by their sound**: each track's sound fingerprint (a short summary, not the sound itself) and length are looked up on AcoustID, which links to MusicBrainz. The album most tracks are on is filled in. This needs a free AcoustID app key: sign in at acoustid.org, choose "Register a new application", and paste its API key into the box next to the button.
- **Discard** throws the recording away.

## 5. Save

- **Clean up**: **Remove clicks** smooths over a record's clicks and pops (the music itself isn't touched). For mains hum choose **50 Hz** (UK, Europe, Australia, most of Asia) or **60 Hz** (North America), or **Keep** to leave the sound as it is.
- **Format**: FLAC (lossless, about half the size, titles and cover inside the file) or WAV.
- **Save in** and **File names**: the same kind of pattern as ripped CDs.
- Press **Save to My Music**.

If Disc Harbor was closed before a recording was saved, it offers to **Cut it into tracks and save them** the next time.
