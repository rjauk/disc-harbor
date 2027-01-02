# Sending music to a MiniDisc

1. Select tracks, an album or an artist in [My Music](My-Music).
2. Choose the **record mode** in the middle column.
3. Press **Send >>**, drag the selection onto the disc, or double-click a track.

The tracks are added to the end of the disc in the order shown. The middle column shows how many tracks are selected, how much time (or space) they need, how much is free, and how much will be left after them. The bar under the disc shows the same thing: blue is used, amber is the selection.

If not everything fits, Send adds the tracks that fit, in order, and says which were left out.

## Record modes (Net MD)

| Mode | Fits on an 80-minute disc | Notes |
|---|---|---|
| **SP** | 80 minutes | Best quality. Plays on every MiniDisc player. |
| **LP2** | 160 minutes | Twice the music. Plays on MDLP players (most from about 2000 on). |
| **LP4** | 320 minutes | Four times the music, lower quality. MDLP players. |

LP2 and LP4 are encoded on your computer by **atracdenc**, a free open-source ATRAC3 encoder that comes with Disc Harbor on Windows and Linux. Its sound is good but not quite as good as Sony's own encoder, especially in LP4. Files that are already ATRAC LP2/LP4 are sent as they are.

If LP2 and LP4 are greyed out, the encoder wasn't found: hover over them, or see the "How to turn on..." hint, and [Settings › Long play](Settings#long-play-lp2--lp4).

For the Hi-MD formats (PCM, ATRAC3plus, Hi-MD LP2/LP4, MP3 as is) see [Hi-MD discs](Hi-MD-discs).

## Gapless albums

**Gapless albums**, under the record mode, sends tracks that follow on in an album (track 3, 4, 5...) so the music runs straight on, with no gap or click between them. Use it for live albums, DJ mixes and albums whose songs flow together. It's off unless you switch it on.

- In **SP**, each track carries straight on from the last.
- In **LP2** and **LP4**, the album is encoded as one piece and then cut at the track boundaries, so its first track takes longer to start.
- On Hi-MD it works in the ATRAC formats (not PCM or MP3).

With it off, every track is sent on its own.

## Track names on the disc

Songs go onto the disc under their own name ("Harbour Lights"): on an album by one artist, the disc's title can say who it's by. When the music you've picked includes songs from a compilation (an album by various artists), **Artist - Title for compilation songs** appears under the record mode. Ticked (as it starts), those songs are named "Artist - Title" on the disc; other songs keep just their name. Untick it to use song names only. [Settings › Track titles](Settings#track-titles) has the same choice, plus "Artist - Title" on every song.

## While music is being sent

The tracks waiting to be recorded appear in the disc's track list with their progress, and an estimate of the time left. You can keep browsing, listening and adding more.

- The **x** next to a waiting track cancels just that track.
- **Cancel all** stops the track being recorded and drops every track still waiting for that recorder.

Track titles are written to the disc as described in [Track names on the disc](#track-names-on-the-disc). MiniDisc titles hold letters, numbers and basic punctuation; accents are simplified.

## Making a disc that plays in any MiniDisc player

SP, LP2 and LP4 only exist on discs in standard MD format. If your Hi-MD recorder has a disc formatted as Hi-MD, press **Make an SP disc...** on its tab for the steps: put in a standard 60, 74 or 80-minute disc, set the recorder's **Disc Mode** to MD, erase or format the disc on the recorder if it was Hi-MD, and plug it in again. It then connects as Net MD. (1 GB Hi-MD discs can't be used in MD format.)
