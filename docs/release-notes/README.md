# Release notes

One file per release, named exactly after the tag: `vX.Y.Z.md` (e.g.
`v1.6.0.md`). Written for **users**, in the project's trilingual style
(zh + en, ja where it matters), and committed **in the release PR** so the
notes are reviewed like code.

At tag-build time, [`release.yml`](../../.github/workflows/release.yml) uses
this file as the GitHub Release body **and** the in-app update pop-up notes
(via `latest.json`). If the file for a tag is absent, CI falls back to the
annotated tag message.

Two rules that exist because we got burned:

- **Notes must be final before the tag is pushed.** `latest.json` freezes the
  notes at draft-generation time — hand-editing the GitHub release page later
  changes the web page only; the in-app pop-up keeps the frozen text.
- **Don't hand-write notes anywhere else.** A notes file outside this
  directory (the old root `RELEASE_NOTES_v1.5.0.md`) is wired to nothing and
  will drift from what users actually see.

## The first release that ships macOS

The macOS DMG is ad-hoc signed and not notarized, so Gatekeeper blocks its
first launch. The notes of the first release that includes it must therefore
carry the install steps in **all three languages** (en / zh / ja), not just
zh + en:

- drag **mutsumi** into Applications and run it from there (not from the DMG
  or Downloads, or updates fail);
- approve the first launch: System Settings → Privacy & Security → Open Anyway
  on macOS 15+, Control-click → Open on macOS 13–14;
- one sentence on why it is unsigned (no paid Apple Developer account), and
  that each update may ask once for Keychain access if a Qwen API key is saved.

Link the README's macOS install section for the full steps. Later releases only
need a one-line pointer to it.

See [`docs/RELEASING.md`](../RELEASING.md) for the full release ritual.
