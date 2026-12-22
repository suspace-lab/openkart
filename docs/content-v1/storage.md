# OKRM project storage profile

[Content v1](README.md) · [Package rules](package.md) · [Binary vectors](example.md#packed-vectors)

## Representation

Use the existing [manifest](../../crates/archive/src/vfs/manifest.rs) and
[pack](../../crates/archive/src/vfs/pack.rs) layouts through a separate content profile. The
source tree and the packed tree expose identical logical bytes. A packer
accepts a validated loose collection and emits a directory with only these
files.

```text
manifest.okrm
packlets/<lowercase wire SHA-256>.okpk
```

OKRM v1 (OpenKart Resource Manifest) stores one project view. OKPK v1
(OpenKart Package) stores one packlet. Require the four ASCII magic bytes
`OKRM` or `OKPK` respectively at offset 0 and little-endian u16 version 1
at offset 4. The manifest view count at offset 6 is u16 1. Keep all other
project layout and codec bytes unchanged, including MICRO framing.
The C3 adapter must write these headers before computing wire digests and
check them before parsing. Use profile-specific entry points for the calls
below. Existing archive entry points retain their original headers.
The project view contains exactly `meta/files.json` and one
`parts/<lowercase raw SHA-256>` binding per distinct source chunk.
The index is itself one ordinary blob. Its `openkart.files/1` tag selects
this profile. Reject other project layouts, legacy views, source recipes,
private transcoded entries, volumes and extra disk objects in full verification.
The archive reader retains its existing compatibility modes outside this path.

## Logical index

1. Traverse validated paths in ascending ASCII byte order, rooted at the
   collection. Include `deps/<id>/` prefixes. Do not include the generated
   index itself. Preserve all source bytes. Split each file at fixed
   8,388,608-byte boundaries. Every nonfinal part has exactly that length.
   The last part has 1–8,388,608 bytes. Exact multiples have no empty tail.
2. Write one row per path with byte `length`, `sha256` of the whole file
   and an ordered `parts` array of raw chunk hashes. Repeated hashes in one
   array are legal. For identical digests confirm equal length and bytes
   while building. Deduplicate the bytes globally. Reject any mismatch.
3. Encode the [files schema](schema.json) as compact ASCII JSON, sorted
   keys at every level, decimal integers, unescaped slashes, no whitespace
   or terminal newline. Top keys are `files` then `schema`. Row keys are
   `length`, `parts`, `path`, `sha256`. Reject an index larger than 8 MiB,
   a duplicate path, a hash collision with the index or a path outside
   the [collection limits](package.md#text-paths-and-limits).
4. A reader first resolves `exact_binding(0,"meta/files.json")`, verifies
   the entry and parses its bytes. Require canonical re-encoding equality.
   Check count and lengths, sorted paths and exact set equality between
   referenced raw hashes and `parts/` paths. Each path suffix must equal
   its blob SHA-256. Reject an entry reused under any other key.
   Verify aggregate logical sizes **before** reading content.

## Deterministic packing

Assign groups by referenced role. The owner of a track is its qualified
`packageId/assetId`. Use empty owner for the other domains.

| Stage | Role | Domain |
| ---: | --- | --- |
| 0 | Generated index alone | 8 catalog |
| 1 | Package, track, kart and character descriptors | 8 catalog |
| 2 | Route and collision | 9 track |
| 2 | Kart physics | 10 shared |
| 3 | Track scene, minimap, preview and music | 9 track |
| 3 | Kart and rider models, attachments, engine sound | 10 shared |

For a shared chunk use the lowest stage among its references. Stage 1
always uses domain 8. At stages 2 and 3 use domain 9 only if **all**
references belong to one track. Otherwise use domain 10. Fix each chunk's
ordering key to the earliest `(path, zeroBasedPartNumber)` across references.
Sort groups by numeric stage, numeric domain and owner bytes, then members
by ordering key. No group crosses a pack boundary with another group.

- Use STORE (0) for the generated index and standalone PNG chunks. For
  source JSON shorter than 8192 bytes use MICRO (4). Use ZSTD (3)
  otherwise. Decide the codec from the ordering key's path and chunk
  length. The existing builder combines consecutive MICRO entries up
  to 64 KiB. Shared offsets are valid only under its micro-block rules.
- Greedily append until the next entry would exceed 12 MiB uncompressed
  or 4,096 entries. Flush on a group change. Call
  `pack::build(inputs, concatenated_raw, pack::encode_zstd)`. The wire
  size includes the aligned table. If above `PROJECT_BLOB_LIMIT` (16 MiB),
  bisect at `floor(count/2)` and build left then right recursively.
  For a single oversized result retry STORE once, then fail `limit`.
  Never truncate or enlarge the archive constants.
- The reference encoder uses the workspace lockfile. A different encoder
  may change wire hashes. Require byte-for-byte repeatability with the same
  tool revision and settings. A codec upgrade requires refreshing wire
  vectors while preserving file and gameplay identities.

## Table construction

Use the Rust constructors. The table below defines the complete mapping
from the packing plan. All offsets are relative to the start of one OKPK.

| Field | Value |
| --- | --- |
| `Packlet.content_merkle_root` | `pack::merkle_root` over raw member SHA-256 values in entry order |
| `wire_sha256, wire_len` | SHA-256 and length of the complete OKPK |
| `volume, volume_offset` | `ONLINE_OBJECT` (65535), 0, even for local files |
| `era_mask, domain, stage, local_only` | 0, group domain, group stage, false |
| `Blob.packlet_id, entry_index` | Zero-based pack order and entry order |
| `codec, media` | Returned entry codec, 0 |
| `wire_offset, wire_stored_len, raw_len` | Returned `offset, stored_len, raw_len` |
| `crc32c, sha256` | CRC32C and SHA-256 of the raw member |
| `Tables.project` | true |
| `paths` | All virtual keys sorted by ASCII bytes |
| `blobs` | One per member in pack order, then entry order |
| `views[0]` | `[pathIndex,blobIndex]` pairs in path order |
| Remaining in-memory views | Empty. Only view 0 goes on disk |

Use `Manifest::from_tables` then `encode`. Parse the result before
publication. OKPK uses a 64-byte header, 48-byte entries and a payload
start rounded up to 4096 bytes. OKRM has a 24-byte header, 80-byte
packlet rows, 24-byte blob rows, a parallel 32-byte digest array, a
prefix-compressed path pool and one counted view. All integer fields
are little-endian. Do not serialize Rust object layouts.

## Read and verify

1. Preflight the 24-byte header, version and view count before calling
   `Manifest::parse`. Limit OKRM to 8 MiB, packlets to 20,000, paths and
   blobs to 20,000 each. Require equal positive path and blob counts.
   Check row arithmetic and the counted view length against the input.
   Preflight the prefix pool with a maximum reconstructed key length of
   70 bytes. This bounds expansion before the general parser allocates
   strings. Enforce the count and project restrictions above.
2. On first use of each packlet open its fixed hash name relative to the
   packlets directory. Require exact declared wire length and cap entries
   at 4,096. Call `Pack::parse(bytes, Some(root), Some(wire_sha256))`.
   Compare every `Blob::entry()` for `manifest.pack_members(id)` with the
   matching table entry, including index, offset, both lengths and codec.
   Reject an unsupported codec, bad domain or extra member. Verify the
   stage-0 singleton uses STORE. Reject DEFLATE for this profile.
3. Use `Pack::read(bytes, entry_index, Some(crc32c))`, including for
   the index. Check each expected chunk length. Reassemble in file order
   and verify final count and file SHA-256 before passing bytes to a
   decoder. For a streaming decoder hold unpublished results until the
   final comparison. Never resolve through locale fallback.
4. Runtime reads only needed groups. Cache verified immutable pack bytes
   by wire digest and decoded chunks by raw digest. Limit idle cached bytes
   to 64 MiB per mount, evict least recently used unpinned buffers and
   reverify a reopened object. Attach an error to the requesting path.
   Full `verify` visits every member, rechecks group and codec policy,
   validates every logical file and recomputes package and dependency
   digests. Report both manifest SHA-256 and root package digest.

## Publication

Require a fresh output path outside the source tree. Refuse overlap in
either direction, including resolved aliases. Write an exclusively created
sibling staging directory on the same filesystem. Build bounded batches
from an immutable snapshot or a private disk spool. Write and flush
packlets, then the manifest. Perform full read-back verification and
compare the input and output file inventories. Synchronize files and
the directory where supported. Publish with an atomic no-replace directory
rename or return an error if that guarantee is unavailable. On failure
remove only the invocation's own staging tree. Never replace an existing
release, including one that appeared concurrently.

For incremental distribution, compare manifest wire hash sets and copy
only missing packlets. Verify all referenced objects before switching to
a new immutable root. Retain old roots until their sessions release them.
Network fetching, automatic updates and signing are outside the local
reader. A trusted remote catalog would need to authenticate the manifest
digest separately.
