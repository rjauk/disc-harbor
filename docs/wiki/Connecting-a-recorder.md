# Connecting a recorder

Disc Harbor talks to **Net MD** recorders over USB: Sony's MZ-N and MZ-NH Walkmans (MZ-N510, N710, N910, N10, NH600, NH700, NH900, NH1 and others), MZ-RH710/910/10 and MZ-RH1, Net MD decks and hi-fi systems (MDS-JB980, MDS-S500, CMT ranges), and models from Aiwa, Sharp, Panasonic and Kenwood. No Sony software or drivers are needed.

1. Plug the recorder in with its USB cable, switch it on and put a disc in.
2. It appears on the right. If it doesn't, press **Connect** (or **Look for recorders**).

## First time on Windows: the USB driver

The first time a Net MD recorder is plugged in, Windows hasn't given it a driver yet (it shows as "Unknown device"). Disc Harbor offers **Set up USB driver**: it attaches the *WinUSB* driver that comes with Windows. Choose **Yes** when Windows asks. This is needed once per computer.

If nothing is found, press **USB devices** on the main screen. It lists every USB device Windows can see, with a **Set up driver** button next to any device without a driver, and **Open Device Manager**.

## First time on Linux: the permission rule

`install.sh` offers to add a USB permission rule (it asks for your password once). Without it, Linux doesn't let Disc Harbor use the recorder. If you skipped it, run `./install.sh` again, then unplug the recorder and plug it in again.

## Several recorders

Each recorder gets its own tab at the top of the right-hand side. The **+ Find recorders** tab looks for another one. Click a tab to choose which recorder Send goes to.

![Three recorders in tabs: two Net MD recorders and a Hi-MD recorder](images/tabs.png)

## Hi-MD recorders

A Hi-MD recorder with a Hi-MD disc (or a standard disc formatted as Hi-MD) shows up on the computer as a drive rather than as a Net MD device. Disc Harbor finds it by itself and gives it a tab marked **Hi-MD mode**. See [Hi-MD discs](Hi-MD-discs).

Hi-MD recorders with a standard disc in MD format connect as normal Net MD recorders.

## The demo recorder

**Try demo disc** opens a pretend recorder with a disc of sample tracks, so you can try sending, renaming and grouping without hardware. **Close demo** removes it.

## Buttons on the recorder's tab

- **Reload disc**: read the disc again (after swapping discs, for example).
- **Disconnect**: end the session. A card shows the recorder finishing up (a Hi-MD recorder stops its disc), asks you to wait while the recorder finalises the disc (its screen shows "Accessing"), tells you when it's safe to unplug, and says "All done" once it's unplugged.
- **Open drive** (Hi-MD): show the disc's drive in the file browser.
