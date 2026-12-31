# Changes made by Disc Harbor

This folder is a copy of the `minidisc` library, version 0.1.3
(https://github.com/G2-Games/minidisc-rs, MIT OR Apache-2.0; see
`LICENSE-MIT` and `LICENSE-APACHE2`), used in place of the crates.io release
(see `[patch.crates-io]` in Disc Harbor's `Cargo.toml`). Each change is
marked "Disc Harbor patch" in the code:

- `src/netmd/base.rs`: waiting for a reply no longer doubles without limit
  (which could wait practically forever and overflow); each wait is at most
  half a second, and it gives up after about five minutes.
- `src/netmd/interface.rs`: a recorder that answers "still busy" more than
  four times no longer crashes the caller (`unreachable!`); it is waited
  for up to about half a minute and then reported as an error.
- `src/netmd/utils.rs`: removed redundant brackets (a compiler warning).
- `src/netmd/base.rs` and `src/netmd/interface.rs`: the "usb connection
  error" and "communication with the device failed" messages now include
  the error underneath, so a recorder that can't be opened says why.
