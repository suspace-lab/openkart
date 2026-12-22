# Package and resolver contract

[Content v1](README.md) · [JSON Schema](schema.json) · [Example](example.md)

## Documents

Use JSON Schema Draft 2020-12. Load the bundled schema offline. Select the
expected `$defs` member from the referring field and check the exact `schema`
string before deserializing. A document passing a different branch of
`oneOf` is invalid at this reference. The schema supplies required keys,
types, enum values and inclusive bounds. The checks below also apply.
Mirror these constraints with typed Rust structs and `deny_unknown_fields`.
Run schema and Rust validators over the same corpus in CI.

| Document | Location or referring field | Definition | Consumer |
| --- | --- | --- | --- |
| `openkart.package/1` | `meta/package.json` | `package` | Catalog and dependency resolver |
| `openkart.track/1` | `tracks/<id>/track.json` | `track` | [Course compiler](track.md) |
| `openkart.route/1` | `track.route` | `route` | Sections, gates, slots and resets |
| `openkart.kart/1` | `karts/<id>/kart.json` | `kart` | Vehicle loader |
| `openkart.physics/1` | `kart.physics` | `physics` | [Vehicle parameters](assets.md#driving-profile) |
| `openkart.attachments/1` | `kart.attachments` | `attachments` | Rigid actor placement |
| `openkart.character/1` | `characters/<id>/character.json` | `character` | Rigid rider |
| `openkart.files/1` | Packed view only, `meta/files.json` | `files` | [Reassembly](storage.md) |

The slash suffix is the format major. Unknown majors, fields and unsupported
capabilities fail closed. A new required field, different units, changed
defaults or expanded grammar requires a new suffix. Keep old readers and
convert into the same in-memory types. A package release version is an exact
three-component string with no pre-release, build suffix or range. It can
change without a format change. Version the driving profile and storage
profile independently. A migration writes a new tree, runs full validation
and retains the source unchanged.

## Text, paths and limits

- Require one UTF-8 JSON value, no BOM, no duplicate member names at any
  depth, no unpaired surrogates, maximum depth 64. Reject duplicates while
  tokenizing, before constructing a map. Require complete matches for schema
  patterns, including the last byte. Text must have a non-whitespace character.
  Keep Unicode code points intact. Only IDs and paths participate in lookup.
- Decode numbers as finite binary64, reject overflow, and require integral
  value for integer fields. Check ranges before conversion. Recheck geometric
  constraints after rounding. Use [course arithmetic](track.md#coordinates)
  for geometry. Store integer time in milliseconds.
- Use exact, lowercase ASCII path components separated by `/`. Apply
  `$defs.path` to both the reference and the final logical path. Reject
  components ending in a dot, reserved device stems `con`, `prn`, `aux`,
  `nul`, `com1`–`com9` and `lpt1`–`lpt9` before the first dot. Reject
  leading dots, empty segments, backslashes, absolute paths, drive prefixes,
  URI syntax and encoded separators. Never decode percent escapes or fold case.
- Open a directory handle once. Walk regular files relative to it. Reject
  symlinks, junctions, other reparse points, devices and non-regular entries.
  Check the actual on-disk spelling at every level, including on case-insensitive
  systems. Use no-follow handle-relative opens or equivalent OS guarantees.
  Bound reads by the declared limit plus one byte. Reject size changes,
  short reads and file replacement during capture. Never execute content or
  perform a network lookup.
- Limits use binary MiB. Apply them before allocation and again after
  decompression, with checked addition and multiplication. Count repeated
  references to a path once and different paths with identical bytes separately.

| Resource | Hard limit |
| --- | --- |
| One mounted collection including dependencies | 16,384 logical files, 4 GiB logical bytes, 64 MiB source JSON total |
| Any file | At least 1 byte, at most 256 MiB |
| Package, track, kart, character, physics or attachment JSON | 1 MiB each |
| Route JSON | 16 MiB |
| Packed file index | 8 MiB, counted separately |
| One PNG or WAV | 32 MiB or 64 MiB respectively |
| GLB | 256 MiB including at most 8 MiB of JSON |

## Resolve a collection

1. Select the source only through `--content DIR` or the new typed API.
   Exactly one marker must exist at the root. `meta/package.json` selects a
   loose tree. `manifest.wkrm` selects the [packed profile](storage.md).
   Reject both, neither or any adjacent `aaa.pk`. Never probe a legacy
   mount on failure. A package is immutable for a session.
2. Define package-local paths relative to the directory containing `meta/`.
   Read the root manifest. Its own three ID lists may contain empty lists
   but at least one asset must be present. For each ID open exactly the
   descriptor in the table above. Require descriptor ID equality. Resolve
   paths inside a descriptor relative to **its own asset directory**.
   Require distinct paths for scene and collision, and for physics and
   attachments. Payload references cannot cross asset directories.
3. A dependency `{id, version, sha256}` mounts at `deps/<id>/` under the
   root. Require exact manifest ID, version and [package digest](#package-digest).
   The root lists every direct dependency once. Each dependency must have
   an empty dependency array. Reject self-reference, duplicate IDs, nested
   dependencies, undeclared mounts or any mismatch. No version negotiation.
   Before C4 accept only an empty dependency list and report
   `unsupported_feature` for a nonempty one.
4. Build keys `(packageId, kind, assetId)`. A selector is `packageId/assetId`
   within a specified kind, or a short ID unique across the mounted collection
   for that kind. Conflicts report sorted qualified choices. Preserve the
   originating package for every reference. Dependencies can supply entire
   assets, never implicit replacements. Resolve names for display only,
   trying exact requested locale, base language, then `en`. Use `en`
   when no locale is supplied. Sort by qualified ASCII ID for each kind.
5. Full validation visits every descriptor and reachable resource.
   Reject any extra file, including old builds, scripts, undeclared thumbnails
   and editor metadata. Empty directories have no meaning. Editors export
   into a separate tree. Only a race selection requires all three kinds.
   A track-only tree can validate, list and pack.
6. For a race, pin descriptors, selected simulation inputs and any declared
   dependency digest before creating the first world. Read presentation files
   only for a desktop selection. A retry uses the same prepared inputs.
   A new selection reopens the root. A validator or packer uses a complete
   snapshot, and rejects changed files before publishing.

Catalog discovery reads descriptors only. It checks dependency identity and
version, deferring dependency byte verification to selection or full validation.
For loose dependencies, strict pin verification streams all their files
without media decoding. For packed dependencies derive the pin from the
verified file index and require matching bytes when reading each file.
A catalog entry alone does not certify that all referenced data are present.

## Package digest

Let `H` be SHA-256, `u32` and `u64` unsigned little-endian values, and
`str(s)` be `u32(byte_length)` followed by the UTF-8 bytes. A quoted
`\0` below represents one zero byte. Hashes inside a byte sequence are
32 raw bytes. JSON and file names use 64 lowercase hexadecimal digits.

```text
row     = str(package_local_path) || u64(file_length) || H(file_bytes)
package = H("openkart.package/1\0" || u32(row_count) || concat(rows))
```

Rows cover the manifest itself and all declared files **owned by that
package**, in ascending unsigned path-byte order. Exclude the `deps/`
subtree, derived indexes, transport files and directories. Root dependency
pins are already inside its manifest. No JSON reformatting, newline changes
or media conversion during packing. Even a whitespace edit changes the
package digest. [Race compatibility](runtime.md#race-identity) uses the
compiled data. Never treat a locally calculated digest as publisher identity.
