# Origin

The code of this crate was taken from the `crates/protocol` directory of
[Mumcord](https://github.com/Mumcord/mumcord) at commit
`feae089efbd4377c6c30c2f4c265162db7d17f22` and continues here with a fresh history under
`MIT OR Apache-2.0`. Mumcord itself is licensed under `AGPL-3.0-only`; the crate was relicensed
with the consent of all its contributors.

Parts that come from Mumble keep their BSD-3-Clause licence; see [NOTICE](NOTICE).

## Protocol definitions

`proto/Mumble.proto` and `proto/MumbleUDP.proto` come from the `src/` directory of
[Mumble](https://github.com/mumble-voip/mumble). They currently match the `1.6.x` branch at commit
`95743d3e2ee12052cddf96f0ed831696c86f98e5`, apart from the copyright line, which keeps the years of
the copy this crate started with.
