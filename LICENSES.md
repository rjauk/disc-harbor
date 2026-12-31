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
| atracdenc 0.2.3 with libsndfile 1.2.2 (LP2/LP4 encoder, Linux and Mac) | built from their authors' releases by `packaging/package-linux.sh` and `packaging/package-macos.sh` | LGPL-2.1 (both) | Unmodified, run as a separate program. On Linux it uses the system's libsndfile; inside the Mac app libsndfile is built into the encoder (the Mac has none). Both sources (`atracdenc-0.2.3-source.tar.xz`, `libsndfile-1.2.2-source.tar.xz`) are attached to every release, so the encoder can be rebuilt or relinked; the licence texts are in the app's Licences folder. |
| Hi-MD writer, `disc-harbor-himd` ([`himd-writer/`](himd-writer)) | [`himd-writer/LICENSE`](himd-writer/LICENSE), [`NOTICE.txt`](himd-writer/NOTICE.txt) | GPL-2.0-only | A separate program, ported from [himd-js](https://github.com/asivery/himd-js) ([`third_party/himd-js`](third_party/himd-js)). See below. |

## The Hi-MD writer is a separate program

The code that writes to Hi-MD discs is ported from himd-js, which is
licensed under the GPL **version 2 only**. That licence can't be combined in
one program with libraries under Apache-2.0 (such as winit, which draws the
window) or GPL-3.0, which Disc Harbor needs. So:

- The Hi-MD writing code lives in its own program, **disc-harbor-himd**
  (the [`himd-writer/`](himd-writer) folder), under GPL-2.0-only. It's built
  only with libraries that may be used under the MIT licence (listed in its
  [`NOTICE.txt`](himd-writer/NOTICE.txt)), none of the app's others.
- Disc Harbor (GPL-3.0-or-later) contains none of that code. It starts the
  writer as a separate process and exchanges only a small job file (which
  disc, which audio files, which titles), a result file and progress lines
  with it, the way it runs the atracdenc encoder.
- The downloads carry both programs side by side, each with its own licence
  text, and the source of both is in this repository. Under both licences
  that's an "aggregate" of separate programs, which they allow.

`cargo build` builds both programs (the folder is a Cargo workspace).

## Names

MiniDisc, Net MD, Hi-MD, ATRAC and Walkman are trademarks of Sony. Disc
Harbor is an independent project, not made or endorsed by Sony. Album and
track details come from MusicBrainz (data under CC0) and covers from the
Cover Art Archive.
