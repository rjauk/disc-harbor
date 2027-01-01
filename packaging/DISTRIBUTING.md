# Giving out Disc Harbor: Windows, Linux and Mac

Disc Harbor is built for each system on that system. This computer can
build the Windows version (double-click **packaging/Make package.cmd**). The
Windows, Linux and Mac versions are built by **GitHub Actions**, GitHub's
free build service, every time you upload a change and, when you mark a new
version, it makes a download page with the files.

> GitHub often has no Mac free to build on. So a release is drafted as soon
> as the Windows and Linux builds are done, without waiting for the Mac. The
> Mac download is added to the release (even one already published) when
> its build finishes. If it doesn't, the **Mac download** build tries again
> by itself every 6 hours for two weeks, and can be started by hand:
> **Actions › Mac download › Run workflow**. Ordinary uploads don't build
> the Mac version, only new versions do. With a Mac of our own set up as a
> GitHub runner, set the repository variable `MAC_RUNNER` to its label and
> the Mac builds run there instead.

## One-time set-up

1. Make a free account on github.com.
2. Install **GitHub Desktop** (desktop.github.com) and sign in.
3. In GitHub Desktop: **File › Add local repository**, choose the `app`
   folder, and accept the offer to **create a repository** there. Then
   press **Publish repository**. Choose *Private* if you'd rather nobody
   else sees it (private projects get a few hundred free build minutes a
   month; public ones are free without limit).

   The `.gitignore` file keeps out what shouldn't be uploaded: the built
   programs, the screenshots, and `.cargo/config.toml` (it holds this
   computer's Windows user name).
4. On github.com, open the project's **Actions** tab: a build named
   *Build and release* starts with each upload. A green tick means it
   built (Windows and Linux; the Mac too for a new version); the packages are under the run's **Artifacts** for
   a week, handy for trying a Mac or Linux build before releasing it.

### Or: let the assistant do the uploading (no GitHub Desktop needed)

This computer already has Git and the GitHub command-line tool (`gh`), so
the assistant can create the project on GitHub, upload it, watch the
builds and fix what fails. It needs two things from you:

1. **Sign in once.** Open a terminal (Start › "Terminal") and run
   `gh auth login`. Choose *GitHub.com*, *HTTPS*, *Yes* (to use it with
   Git) and *Login with a web browser*, then type the code it shows into
   the page that opens. Your password stays with GitHub; the tool keeps a
   sign-in token on this computer, and you can sign out any time with
   `gh auth logout` (or revoke it on github.com › Settings › Applications).
2. **Allow publishing** in this project's approvals in Craft Anything
   ("publish": *allow*, or *ask me* to approve each upload).

Then say whether the project should be **private** or **public**, and what
to call it (e.g. `disc-harbor`).

You can also upload yourself without GitHub Desktop: double-click
**Publish to GitHub.cmd** in the packaging folder. The first time it creates the
private project `disc-harbor` and uploads everything; after that it sends
the saved changes (and version tags). It then opens the builds page.

## Releasing a new version

1. Change the version to the new number, e.g. `0.2.0`, in **both**
   `Cargo.toml` and `himd-writer/Cargo.toml`, and add a "What's new"
   section to `packaging/release-notes.md` (it becomes the release page's
   text). Commit (*"Release 0.2.0"*) and **Push** in GitHub Desktop.
2. In GitHub Desktop's **History**, right-click that commit › **Create
   Tag...**, name it `v0.2.0` (a `v` and the same number), then **Push
   origin** again. Tags can't be moved or deleted afterwards, so check the
   number first.
3. The build runs (about 10 minutes). It checks the tag and the version
   agree, then drafts a release with the downloads, the atracdenc source
   and a checksum file. On github.com open **Releases**, check the draft,
   and press **Publish release** (as the latest release). Its address is
   the one to give people, and copies of Disc Harbor from 0.1.5 on offer
   **Update now** to it.

| Download | For |
|---|---|
| `DiscHarbor-0.2.0-windows-x64.zip` | Windows 10 and 11 |
| `disc-harbor-0.2.0-linux-x86_64.tar.gz` | 64-bit Linux (Ubuntu 22.04 or newer, and similar) |
| `DiscHarbor-0.2.0-macos.dmg` | macOS 11 or newer, Apple silicon and Intel (when GitHub had a Mac free, see above) |

## Warnings people will see (and how to remove them later)

- **Windows**: "Windows protected your PC" until the program is signed with
  a code-signing certificate (bought from a certificate seller, roughly
  £100-300 a year). Without one: *More info › Run anyway*.
- **Mac**: "can't be opened because Apple cannot check it". Without an
  Apple Developer account (US$99 a year) the app is only signed "ad hoc":
  people right-click › *Open* the first time. With an account, set
  `MACOS_SIGN_IDENTITY` and notarise the .dmg (`xcrun notarytool`).
- **Linux**: no warning; `install.sh` asks for the password once to let
  the app use MiniDisc recorders over USB.

## Building by hand

- Windows: double-click `packaging/Make package.cmd` (or run `packaging\package.ps1`).
- Linux: `bash packaging/package-linux.sh` (needs Rust, `build-essential`,
  `pkg-config`, `libasound2-dev`, and `cmake`, `curl` and `libsndfile1-dev`
  to build the atracdenc it includes).
- Mac: `bash packaging/package-macos.sh` (needs Rust and Xcode's command
  line tools).

Everything ends up in the `dist` folder.

## What differs between systems

LP2/LP4's encoder (atracdenc) comes with the Windows and Linux versions;
on a Mac the person installs it themselves (the Read me says how).
Recording one app's sound, the USB driver set-up and installing from
inside the app are Windows-only. Ripping CDs (Linux: /dev/sr0, which
desktop users may read), writing to Hi-MD discs, **Update now** and
connecting to network folders by address work on Windows and Linux (on a
Mac a share is connected in Finder first; Hi-MD writing there is "MP3 as
is" only, because macOS 26 refuses the recorder's USB connection. The
Direct USB take-over in himd-writer/src/mac.rs and mac_host.rs is behind
an experiment switch in Settings.) On Linux, recording goes through the desktop's sound server
(PipeWire or PulseAudio) with `pactl` and `parec` from `pulseaudio-utils`,
and network folders are connected with GVFS (`gio`, as the file manager
does). Everything else is the same everywhere.

## The Hi-MD writer ships alongside

The Hi-MD writing code is ported from himd-js, which is GPL-2.0-only. That
can't legally be combined with some libraries the app needs (Apache-2.0
and GPL-3.0 ones), so it's a separate program, `disc-harbor-himd`
(`himd-writer/`, GPL-2.0-only, MIT-licensed libraries only). Disc Harbor
runs it and talks to it only through job and result files. Every package
script builds both (`cargo build --release --workspace`) and puts the writer
next to the app, with its licence in the Licences folder. If the writer is
missing, Disc Harbor still views Hi-MD discs and says the writer is missing
when asked to write. See `LICENSES.md`.
