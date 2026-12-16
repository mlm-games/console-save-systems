# console-save-systems

Unified GameCube memory-card save backends in pure Rust: raw card images
(via `gc-memcard`) and Dolphin-style GCI folders (via `gc-card`) behind one
`CardBackend` trait — list, read, write, delete saves and report free space.

Payloads are block-aligned (8192 bytes per block) on both backends, matching
how the formats store save data on disk.

Part of the `console-*` family alongside `console-formats` (file-format
parsers). Pure data layer: no emulator or frontend types.
