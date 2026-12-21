# Licences

## Disc Harbor

Disc Harbor is free software: you can use, share and change it under the
terms of the **GNU General Public License, version 3 or (at your option) any
later version**. The full text is in [`LICENSE`](LICENSE). It comes with
**no warranty**.

## What else is in this project

| Part | Where | Licence | Notes |
|---|---|---|---|
| Rust libraries the app is built with (476, e.g. egui, winit, cpal, symphonia, lofty) | downloaded by Cargo when building | MIT, Apache-2.0, MPL-2.0, BSD, ISC, Zlib, Unicode, OFL (fonts) and others; one GPL-3.0 (`diacritics`) | All compatible with GPL-3.0. Every library, its licence and the licence texts and copyright notices it ships with are listed in [`licenses/THIRD-PARTY-LICENSES.txt`](licenses/THIRD-PARTY-LICENSES.txt), which is included in every download. Regenerate it with `packaging/third-party-licenses.ps1` after changing libraries. |
| `minidisc` library 0.1.3 (Net MD) | [`vendor/minidisc`](vendor/minidisc) | MIT OR Apache-2.0 | A copy with three small fixes, listed in [`vendor/minidisc/MODIFICATIONS.md`](vendor/minidisc/MODIFICATIONS.md). |
| atracdenc 0.2.3 (LP2/LP4 encoder, Windows) | [`third_party/atracdenc`](third_party/atracdenc) | LGPL-2.1 (with libgha, BSD-2-Clause) | The unmodified Windows program from its author's release, carried inside the Windows app and run as a separate program. Its complete source (`atracdenc-0.2.3.tar.xz`) is attached to every Disc Harbor release and is at https://github.com/dcherednik/atracdenc/releases/tag/0.2.3. |
| Hi-MD writing (`src/himd_write.rs`, `src/himd_crypto.rs`, `src/himd_scsi.rs`) | [`third_party/himd-js`](third_party/himd-js) | GPL-2.0-only | Ported from [himd-js](https://github.com/asivery/himd-js). See below. |

## Why the downloads can't write to Hi-MD discs

The Hi-MD writing code is ported from himd-js, which is licensed under the
GPL **version 2 only**. That licence can't be combined in one program with
libraries under Apache-2.0 (such as winit, which draws the window) or
GPL-3.0, which Disc Harbor needs. So:

- The programs given out (GitHub releases, and everything the scripts in
  `packaging/` make) are built with `--no-default-features`, which leaves
  those three files out and uses [`src/himd_off.rs`](src/himd_off.rs)
  instead. They show Hi-MD discs but don't write to them.
- The three files stay in the source, under GPL-2.0, so you can build a
  copy with Hi-MD writing for yourself (`cargo build --release`). Don't give
  such a copy to others.

## Names

MiniDisc, Net MD, Hi-MD, ATRAC and Walkman are trademarks of Sony. Disc
Harbor is an independent project, not made or endorsed by Sony. Album and
track details come from MusicBrainz (data under CC0) and covers from the
Cover Art Archive.
