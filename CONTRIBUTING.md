# Contributing to Disc Harbor

Thanks for your interest! Disc Harbor is free, beta software made in spare time. You're welcome to report bugs, suggest features, fork the code and send changes. There's no promise of a reply or a merge, but everything is read.

## Bugs and ideas

Please use **[New issue](https://github.com/rjauk/disc-harbor/issues/new/choose)** and pick **Something isn't working** or **An idea or feature request**. Search the [existing issues](https://github.com/rjauk/disc-harbor/issues) first. Leave out private details (e-mail addresses, keys, file paths you'd rather not share).

## Changing the code

1. **Fork** the project (the **Fork** button at the top of the GitHub page), then clone your fork.
2. Build and test it: see [Building it yourself](README.md#building-it-yourself). `cargo test` should pass, and `cargo build` should give no warnings.
3. Make your change on a branch of your fork, keeping it small and about one thing.
4. Open a **pull request** against `main`, saying what it changes and why, and how you tried it (which recorder, which system). GitHub builds it on Windows and Linux (the macOS build is paused for now).

A few things to know:

- The app is in `src/` (Rust, with the [egui](https://github.com/emilk/egui) user interface). The Hi-MD writer, a separate program, is in `himd-writer/`.
- Keep the app's wording plain and friendly: it's written for people who aren't technical.
- **Only send code you wrote yourself or that comes from an open-source project with a compatible licence** (say which). Please don't send anything taken or decompiled from Sony's software or any other closed software.

## Licence of contributions

By sending a change you agree it's shared under the project's licence:

- the app (everything except `himd-writer/`): **GPL-3.0-or-later** ([LICENSE](LICENSE));
- the Hi-MD writer in `himd-writer/`: **GPL-2.0-only** ([himd-writer/LICENSE](himd-writer/LICENSE)).

See [LICENSES.md](LICENSES.md) for why there are two.
