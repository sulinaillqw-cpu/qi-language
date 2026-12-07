# Bundled shared-source input

`shared-source/MANIFEST.json` freezes the current Lyi source needed by Qi. It is an explicit source bundle, not a claim that an earlier local Git commit contains these bytes. There are no credentials or compiled artifacts in this directory.

The preparation script verifies the exact file set and each raw byte identity before restoring the sibling layout required by Cargo path dependencies. Existing different sibling trees are rejected. Updating this bundle requires a reviewed source update, a new manifest, and compatibility/runtime verification; CI must never regenerate the manifest to pass.

`source_snapshot` is the SHA256 of UTF8 without BOM canonical rows, sorted by ordinal path: `path`, TAB, decimal byte count, TAB, lowercase SHA256, LF. The manifest excludes itself from `files`. Git attributes preserve raw bytes in this bundle and in deliberately malformed fixtures.
