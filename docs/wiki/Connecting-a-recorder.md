# Connecting a recorder

Disc Harbor talks to **Net MD** recorders over USB: Sony's MZ-N and MZ-NH Walkmans (MZ-N510, N710, N910, N10, NH600, NH700, NH900, NH1 and others), MZ-RH710/910/10 and MZ-RH1, Net MD decks and hi-fi systems (MDS-JB980, MDS-S500, CMT ranges), and models from Aiwa, Sharp, Panasonic and Kenwood. No Sony software or drivers are needed.

1. Plug the recorder in with its USB cable, switch it on and put a disc in.
2. It appears on the right in its own tab. There's no need to press anything: give it up to about 30 seconds, as the recorder reads its disc before the computer can see it. If it doesn't appear, press **Connect** (or **Look for recorders**).

While nothing new has turned up, the **+ Find recorders** tab says it's watching for recorders, with a slowly pulsing dot. As soon as a recorder appears on USB, a card says it's **plugged in and getting ready**, with a timer, until its tab opens. The [activity log](Settings#activity-log) notes how long each recorder took.

![Find recorders: a Sony MZ-NH600 plugged in and getting ready](images/arriving.png)

Once the tab is open, the disc shows by itself as soon as the recorder has read it: there's no need to press **Reload disc**. Putting another disc in loads that one, and taking the disc out clears the track list.

## First time on Windows: the USB driver

The first time a Net MD recorder is plugged in, Windows hasn't given it a driver yet (it shows as "Unknown device"). Disc Harbor offers **Set up USB driver**: it attaches the *WinUSB* driver that comes with Windows. Choose **Yes** when Windows asks. This is needed once per computer.

If nothing is found, press **USB devices** on the main screen. It lists every USB device Windows can see, with a **Set up driver** button next to any device without a driver, and **Open Device Manager**.

A Hi-MD Walkman in **Hi-MD mode** never needs this: Windows gives it its own USB storage driver, so it shows up as a drive. Disc Harbor doesn't offer to set up a driver for it. If Windows has ended up with the WinUSB driver on it anyway, see [Troubleshooting](Troubleshooting-and-reporting-bugs#a-hi-md-walkman-stays-at-getting-ready).

Windows remembers drivers for each USB socket separately, so plugging a recorder into a different socket for the first time can ask for the driver again.

## First time on Linux: the permission rule

`install.sh` offers to add a USB permission rule (it asks for your password once). Without it, Linux doesn't let Disc Harbor use the recorder. If you skipped it, run `./install.sh` again, then unplug the recorder and plug it in again.

## Several recorders

Each recorder gets its own tab at the top of the right-hand side. The **+ Find recorders** tab looks for another one. Click a tab to choose which recorder Send goes to. Several recorders can record at the same time.

![Three recorders in tabs: two Net MD recorders and a Hi-MD recorder](images/tabs.png)

Recorders can be plugged in and disconnected at any time, in any order. Disconnecting one only ever touches that recorder: another can carry on recording. Each recorder you disconnect gets its own end-of-session card, named after it and placed side by side with any others, so you can see which one is safe to unplug.

## Hi-MD recorders

A Hi-MD recorder with a Hi-MD disc (or a standard disc formatted as Hi-MD) shows up on the computer as a drive rather than as a Net MD device. Disc Harbor finds it by itself and gives it a tab marked **Hi-MD mode**. See [Hi-MD discs](Hi-MD-discs).

Hi-MD recorders with a standard disc in MD format connect as normal Net MD recorders.

## The demo recorder

**Try demo disc** opens a pretend recorder with a disc of sample tracks, so you can try sending, renaming and grouping without hardware. **Close demo** removes it.

## Buttons on the recorder's tab

- **Reload disc**: read the disc again. It's rarely needed, as the disc loads by itself.
- **Disconnect**: end the session. A card walks you through it: the recorder finishes up (a Hi-MD recorder saves everything and stops its disc), then **Please check (recorder) has finished finalising the disc** (its screen shows "Accessing" while it does; press **It's finished** once that has gone), then it's safe to unplug, then **All done** once it's unplugged, with how many tracks were recorded this session.

![The end-of-session card for a Sony MZ-NH700](images/farewell.png)
- **Open drive** (Hi-MD): show the disc's drive in the file browser.
