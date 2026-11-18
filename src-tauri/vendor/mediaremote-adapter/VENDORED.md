# Vendored: mediaremote-adapter

- Upstream: https://github.com/ungive/mediaremote-adapter
- Commit: `14eed9389241d06e29f7326c19e9ebc6ec8a5f36` (2026-11-11)
- License: BSD 3-Clause (see `LICENSE`)

Only the framework sources (`include/`, `src/adapter`, `src/private`,
`src/utility`, plus `src/test/NowPlayingTest.h`, which `src/adapter/test.m` includes)
and the `bin/mediaremote-adapter.pl` launcher are vendored, unmodified.
The upstream CMake build, test client, editor configs and scripts are omitted.
`src-tauri/build.rs` compiles the sources with `xcrun clang` into a universal,
ad-hoc signed `MediaRemoteAdapter.framework` on macOS hosts.

To update: copy the same paths from a newer upstream commit, update the commit
above, and re-run the macOS media checks in `docs/MACOS-MEDIA-SPIKE.md`.
