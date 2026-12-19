# rustyos-linux-input

Linux `evdev` hardware input reader for the RustyOS desktop. It reads raw
`input_event` records from `/dev/input/event*` and reads absolute axis ranges
with `EVIOCGABS`.

This crate is a marked hardware FFI boundary: it allows `unsafe`, and every
unsafe block has a `// SAFETY:` comment. Pure decoding functions are tested on
the host. Other RustyOS crates use `#![forbid(unsafe_code)]` and call this
crate's safe API.

Owner: RustyOS platform team.
