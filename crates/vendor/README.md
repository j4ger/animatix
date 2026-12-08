# Patched third-party dependencies

These are third-party sources, not Animatix workspace members or downloaded
build caches. The root `Cargo.toml` selects them through `[patch.crates-io]`.
Keep upstream license and provenance files with each copy. First-party structure
and release-version rules must not include this directory, but changes here
must participate in SDK input fingerprints and full CI coverage.

No third-party crates are currently vendored.

Directory relocation must not change dependency behavior. Update Cargo patch
paths, CI classification, structure exclusions and SDK input coverage together.
Do not edit upstream source as part of repository housekeeping.
